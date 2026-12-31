use super::wire::Action;
use crate::{
    host::Host,
    install::{self, Release},
    marker, payload,
};
use anyhow::{Context, Result, ensure};
use aura_data_location::{InstallCopy, Locations};
use aura_launcher::read_install_state;
use aura_runtime_contract::{
    ActiveInstallState, BuildComponentKind, BundleNamespace, ReleaseTrustDomain,
};
use aura_windows_platform::{
    NativeFileIdentity, ProcessIdentity, RetainedProcess, VerifiedFile, child_process_identities,
    inspect_existing_path, open_verified_executable, open_verified_publish_parent, retain_process,
    verify_release_manifest,
};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

pub(super) fn same_file(a: &Path, b: &Path) -> Result<bool> {
    let (a, b) = (inspect_existing_path(a, true)?, inspect_existing_path(b, true)?);
    Ok(a.identity == b.identity && a.final_path == b.final_path && !a.delete_pending)
}

pub(super) fn retained(process: &ProcessIdentity) -> Result<RetainedProcess> {
    let held = retain_process(process.process_id)?;
    ensure!(
        held.identity() == process && held.same_logon()? && held.is_running()?,
        "无法验证进程的用户或启动时间。"
    );
    Ok(held)
}

pub(super) fn parent_of(main: &ProcessIdentity, helper: &ProcessIdentity) -> Result<()> {
    ensure!(
        helper.creation_time_100ns >= main.creation_time_100ns
            && child_process_identities(main.process_id)?.contains(helper),
        "此安装助手不属于目标窗口。"
    );
    Ok(())
}

pub(crate) struct Target {
    pub state: ActiveInstallState,
    pub desktop: PathBuf,
    pub helper: PathBuf,
    pub helper_digest: String,
    core_digest: String,
    pub digest: String,
    pub root: PathBuf,
    pub data: PathBuf,
    held: Vec<VerifiedFile>,
}

fn identity(hash: &mut Sha256, id: &NativeFileIdentity) {
    hash.update(id.volume_serial_number.to_le_bytes());
    hash.update(id.file_id);
}

fn verify_registration(host: &dyn Host, root: &Path, namespace: &BundleNamespace) -> Result<()> {
    let current = match host.installed_root(namespace)? {
        Some(registered) => registered,
        None => host.default_root(namespace)?,
    };
    ensure!(same_file(&current, root)?, "当前用户登记的安装位置已改变。");
    Ok(())
}

impl Target {
    pub(super) fn load(host: &dyn Host, root: &Path, namespace: &BundleNamespace) -> Result<Self> {
        verify_registration(host, root, namespace)?;
        let state = read_install_state(root)?;
        ensure!(
            state.pending.is_none()
                && state.release_descriptor.bundle_namespace == *namespace
                && marker::is_installation_of(root, namespace),
            "安装标识已改变或已有版本正在等待试运行。"
        );
        let locations = Locations::resolve(&host.roots()?, namespace, &InstallCopy::of(&state))?;
        ensure!(
            !locations.fixed_root.join(aura_data_move::JOURNAL_FILE).try_exists()?,
            "数据移动尚未完成。"
        );
        let data = locations.data_root;
        let held = [root, &root.join("versions"), &data]
            .iter()
            .map(|folder| open_verified_publish_parent(folder))
            .collect::<std::io::Result<Vec<_>>>()?;
        let selected =
            aura_launcher::resolve_version(root, &state.active, Some(&state.release_descriptor))?;
        ensure!(
            selected.directory.ends_with(Path::new("versions").join(&state.active)),
            "安装目录与正在使用的版本不匹配。"
        );
        if namespace.trust_domain() == Some(ReleaseTrustDomain::Production) {
            verify_release_manifest(
                &fs::read(selected.directory.join("component-manifest.json"))?,
                &fs::read(selected.directory.join("component-manifest.p7s"))?,
                &state.release_descriptor,
            )?;
        }
        let setup = selected
            .manifest
            .components
            .iter()
            .find(|c| c.kind == BuildComponentKind::Setup)
            .context("当前版本不支持协调退出。")?;
        let core = selected
            .manifest
            .components
            .iter()
            .find(|c| c.kind == BuildComponentKind::Core)
            .context("当前版本缺少后台服务。")?;
        ensure!(setup.relative_path == "aura-setup.exe", "安装助手位置不匹配。");
        let mut hash = Sha256::new();
        hash.update(serde_json::to_vec(&state)?);
        for folder in &held {
            identity(&mut hash, &folder.info().identity);
        }
        Ok(Self {
            state,
            root: root.to_path_buf(),
            data,
            desktop: selected.desktop_executable,
            helper: selected.directory.join(&setup.relative_path),
            helper_digest: setup.content_hash.hex.clone(),
            digest: format!("{:x}", hash.finalize()),
            held,
            core_digest: core.content_hash.hex.clone(),
        })
    }

    pub(crate) fn recheck(&self, host: &dyn Host) -> Result<()> {
        let state = read_install_state(&self.root)?;
        ensure!(state == self.state, "版本指针已改变。");
        let namespace = &state.release_descriptor.bundle_namespace;
        verify_registration(host, &self.root, namespace)?;
        ensure!(marker::is_installation_of(&self.root, namespace), "安装标识已改变。");
        let locations = Locations::resolve(&host.roots()?, namespace, &InstallCopy::of(&state))?;
        ensure!(
            !locations.fixed_root.join(aura_data_move::JOURNAL_FILE).try_exists()?,
            "数据移动尚未完成。"
        );
        let data = locations.data_root;
        for (path, file) in [&self.root, &self.root.join("versions"), &data].iter().zip(&self.held)
        {
            let info = inspect_existing_path(path, true)?;
            ensure!(
                info.identity == file.info().identity && info.final_path == file.info().final_path,
                "安装或数据目录已改变。"
            );
        }
        Ok(())
    }

    /// A published Core can live outside the desktop installation. Retain its actual generation
    /// independently of the desktop receipt and the later enumeration of the installation root.
    pub(super) fn writer(&self, main: &ProcessIdentity) -> Result<RetainedProcess> {
        let mut children = child_process_identities(main.process_id)?.into_iter().filter(|child| {
            child
                .executable_path
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case("aura-core.exe"))
        });
        let process = children.next().context("无法确认数据写入进程。")?;
        ensure!(children.next().is_none(), "有多个写入进程正在运行。");
        let child = retained(&process)?;
        let image = open_verified_executable(&process.executable_path)?;
        let mut digest = Sha256::new();
        std::io::copy(&mut image.file(), &mut digest)?;
        ensure!(
            format!("{:x}", digest.finalize()) == self.core_digest,
            "数据写入进程不属于当前版本。"
        );
        Ok(child)
    }
}

pub(super) struct Package {
    pub action: Action,
    pub version: String,
    pub digest: String,
}

impl Package {
    pub(super) fn new(release: &Release, target: &Target) -> Result<Self> {
        ensure!(
            release.descriptor.bundle_namespace == target.state.release_descriptor.bundle_namespace,
            "此更新包属于另一个安装。"
        );
        ensure!(
            release.version.split('.').count() == 3
                && release.version.split('.').all(|part| !part.is_empty()
                    && part.len() <= 9
                    && part.bytes().all(|b| b.is_ascii_digit())),
            "版本号无效。"
        );
        Ok(Self {
            action: if release.version == target.state.active {
                Action::Repair
            } else {
                Action::Install
            },
            version: release.version.clone(),
            digest: release.descriptor.identity.component_manifest_hash.hex.clone(),
        })
    }

    /// Verify the actual requester, including the executable prefix before its appended archive.
    /// An unsigned test namespace may use only the exact setup binary already installed.
    pub(super) fn authenticate(path: &Path, target: &Target) -> Result<(Self, VerifiedFile)> {
        let held = open_verified_executable(path)?;
        let span = payload::locate(path)?;
        let release = install::read_release(&mut payload::open_in_program(path)?)?;
        let setup = release
            .manifest
            .components
            .iter()
            .find(|c| c.kind == BuildComponentKind::Setup)
            .context("未找到安装组件。")?;
        let mut hash = Sha256::new();
        std::io::copy(&mut held.file().take(span.offset), &mut hash)?;
        let digest = format!("{:x}", hash.finalize());
        ensure!(
            digest == setup.content_hash.hex
                && (release.signature == install::Signature::Verified
                    || digest == target.helper_digest),
            "安装程序身份验证失败。"
        );
        Ok((Self::new(&release, target)?, held))
    }
}
