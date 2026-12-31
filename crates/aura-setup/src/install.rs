//! Installing, upgrading and repairing from a release archive. Files are extracted beside the
//! installation first and moved into place only once complete; the launcher then starts an
//! upgrade as a trial, so a version that does not start leaves the installed one running.
use std::{
    fmt, fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use aura_chrome_domain::protocol::RELAY_PROGRAM;
use aura_domain_common::{ContentHash, ContentHashAlgorithm, ReleaseBundleId};
use aura_launcher::{
    read_install_state, remove_unkept_versions, resolve_version, write_install_state,
};
use aura_runtime_contract::{
    ActiveInstallState, BuildComponentKind, BuildComponentManifest, ReleaseDescriptor,
    ReleaseIdentity, ReleaseTrustDomain,
};
use aura_windows_platform::installer::{RunningProgram, reserve_installation};
use sha2::{Digest, Sha256};

use crate::{
    data_choice,
    folder_check::{self, Size},
    host::Host,
    marker,
    payload::{self, Archive, LAUNCHER},
    private_folder, register,
};

pub const UNINSTALLER: &str = "Uninstall Aura.exe";
pub const PUBLISHER: &str = "Aura Project";

/// Aura is running from the installation, so its files cannot be replaced or removed now.
#[derive(Debug)]
pub struct AuraIsRunning(pub Vec<RunningProgram>);

impl fmt::Display for AuraIsRunning {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Aura 正在运行，请先关闭 Aura。")
    }
}

impl std::error::Error for AuraIsRunning {}

fn is_relay(program: &RunningProgram) -> bool {
    program.path.file_name().is_some_and(|name| name.eq_ignore_ascii_case(RELAY_PROGRAM))
}

/// Chrome's relays running from inside `folder`. Chrome starts a relay again when it needs one,
/// from the registration the running Aura writes, so one left running from a version folder
/// serves nobody and only keeps its folder from being replaced or removed.
fn stop_relays(host: &dyn Host, folder: &Path) -> Result<()> {
    for program in host.running_in(folder)?.iter().filter(|program| is_relay(program)) {
        host.stop(program).with_context(|| format!("cannot stop {}", program.path.display()))?;
    }
    Ok(())
}

/// Refuses while Aura runs from `root`. A relay Chrome left running there is not Aura running;
/// it is stopped instead.
pub fn ensure_not_running(host: &dyn Host, root: &Path) -> Result<()> {
    let (relays, running): (Vec<_>, Vec<_>) =
        host.running_in(root)?.into_iter().partition(is_relay);
    if !running.is_empty() {
        return Err(AuraIsRunning(running).into());
    }
    for relay in &relays {
        host.stop(relay).with_context(|| format!("cannot stop {}", relay.path.display()))?;
    }
    Ok(())
}

/// A refusal the caller words itself: the report keeps this English, and adds the code.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    NotSigned,
    SignatureInvalid,
    FilesMismatch,
    NoPreviousVersion,
    PreviousIncomplete,
}

impl Refusal {
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::NotSigned => "release_not_signed",
            Self::SignatureInvalid => "signature_invalid",
            Self::FilesMismatch => "files_mismatch",
            Self::NoPreviousVersion => "no_previous_version",
            Self::PreviousIncomplete => "previous_incomplete",
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::NotSigned => "this release is not signed",
            Self::SignatureInvalid => "this release's signature is not valid",
            Self::FilesMismatch => "the installed files do not match the release",
            Self::NoPreviousVersion => "there is no previous version to go back to",
            Self::PreviousIncomplete => "the previous version's files are not complete",
        })
    }
}

/// The code of the refusal `error` carries, when the caller words it itself.
#[must_use]
pub fn refusal_code(error: &anyhow::Error) -> Option<&'static str> {
    error.downcast_ref::<Refusal>().map(|refusal| refusal.code())
}

/// A version folder the release has to replace is held by another program. The release itself is
/// fine and can be installed again once that program has let go of the folder.
#[derive(Debug)]
pub struct FolderInUse {
    pub folder: PathBuf,
    pub programs: Vec<RunningProgram>,
}

impl std::fmt::Display for FolderInUse {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names = self
            .programs
            .iter()
            .filter_map(|program| program.path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        if names.is_empty() {
            write!(
                formatter,
                "{} 正被其他程序使用（例如在这个文件夹里打开的终端或资源管理器窗口），关闭后再安装。",
                self.folder.display()
            )
        } else {
            write!(
                formatter,
                "{} 正被 {} 使用，关闭后再安装。",
                self.folder.display(),
                names.join("、")
            )
        }
    }
}

impl std::error::Error for FolderInUse {}

/// `error` as [`FolderInUse`] when Windows refused to move `folder` because something holds it.
fn in_use(host: &dyn Host, folder: &Path, error: anyhow::Error) -> anyhow::Error {
    // ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION
    let held = error
        .chain()
        .filter_map(|cause| cause.downcast_ref::<std::io::Error>())
        .any(|cause| matches!(cause.raw_os_error(), Some(5 | 32)));
    if !held {
        return error;
    }
    let programs = host.running_in(folder).unwrap_or_default();
    anyhow::Error::new(FolderInUse { folder: folder.to_path_buf(), programs })
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Signature {
    /// Checked against the release root built into this program.
    Verified,
    /// A development or test release, which no release root signs.
    NotRequired,
}

pub struct Release {
    pub version: String,
    pub manifest: BuildComponentManifest,
    pub descriptor: ReleaseDescriptor,
    pub signature: Signature,
    /// What the installation takes once extracted.
    pub size: Size,
}

/// Reads the release an archive carries and checks its manifest signature: a production release
/// must be signed by the release root this program carries.
pub fn read_release(archive: &mut Archive) -> Result<Release> {
    let version = payload::version_of(archive)?;
    let folder = format!("versions/{version}");
    let bytes = payload::read_entry(archive, &format!("{folder}/component-manifest.json"))?
        .context("the release has no component manifest")?;
    let manifest: BuildComponentManifest =
        serde_json::from_slice(&bytes).context("the release's component manifest is invalid")?;
    ensure!(manifest.product_version == version, "the release's manifest names another version");
    let descriptor = ReleaseDescriptor {
        bundle_namespace: manifest.bundle_namespace.clone(),
        identity: ReleaseIdentity {
            release_bundle_id: manifest.release_bundle_id,
            component_manifest_hash: ContentHash::new(
                ContentHashAlgorithm::Sha256,
                format!("{:x}", Sha256::digest(&bytes)),
            )?,
        },
    };
    let signature = match manifest.bundle_namespace.trust_domain() {
        Some(ReleaseTrustDomain::Production) => {
            let signature =
                payload::read_entry(archive, &format!("{folder}/component-manifest.p7s"))?
                    .context(Refusal::NotSigned)?;
            aura_windows_platform::verify_release_manifest(&bytes, &signature, &descriptor)
                .context(Refusal::SignatureInvalid)?;
            Signature::Verified
        }
        Some(_) => Signature::NotRequired,
        None => bail!("this release belongs to no Aura installation"),
    };
    let size =
        Size { bytes: payload::extracted_size(archive)?, longest: payload::longest(archive) };
    Ok(Release { version, manifest, descriptor, signature, size })
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Kind {
    Fresh,
    Upgrade {
        from: String,
    },
    Repair,
    Downgrade {
        from: String,
    },
    /// Only moving the installation or its data: the installed program without a release.
    Relocate,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Plan {
    pub root: PathBuf,
    pub kind: Kind,
}

fn compare(left: &str, right: &str) -> std::cmp::Ordering {
    let parts = |text: &str| -> Vec<u64> {
        text.split('.').map(|part| part.parse().unwrap_or(0)).collect()
    };
    parts(left).cmp(&parts(right))
}

/// Where the release goes and what installing it means there. An existing installation of the
/// same namespace is found from its Settings > Apps entry, or in the default folder.
pub fn plan(host: &dyn Host, release: &Release, chosen: Option<PathBuf>) -> Result<Plan> {
    let namespace = &release.manifest.bundle_namespace;
    let default = host.default_root(namespace)?;
    let existing = host
        .installed_root(namespace)?
        .filter(|root| root.join("active.json").is_file())
        .or_else(|| default.join("active.json").is_file().then(|| default.clone()));
    if let Some(root) = existing {
        let state = read_install_state(&root)?;
        let kind = match compare(&release.version, &state.active) {
            std::cmp::Ordering::Greater => Kind::Upgrade { from: state.active },
            std::cmp::Ordering::Equal => Kind::Repair,
            std::cmp::Ordering::Less => Kind::Downgrade { from: state.active },
        };
        return Ok(Plan { root, kind });
    }
    let Some(chosen) = chosen else {
        if default.exists() && fs::read_dir(&default)?.next().is_some() {
            bail!("{} 不是空文件夹，请选择一个空文件夹或新文件夹。", default.display());
        }
        return Ok(Plan { root: default, kind: Kind::Fresh });
    };
    let locations = data_choice::locations(host, namespace, None)?;
    let root =
        folder_check::check_root(&chosen, release.size, &locations, None).map_err(|refusals| {
            anyhow::anyhow!("不能装在 {}：{}", chosen.display(), folder_check::joined(&refusals))
        })?;
    Ok(Plan { root, kind: Kind::Fresh })
}

pub struct Options {
    pub desktop_shortcut: bool,
    /// Applying an update from inside the running installation: the running version's files are
    /// not touched, and the running launcher and uninstaller are moved aside before their
    /// replacements move in.
    pub while_running: bool,
}

/// Leftovers of an earlier run: moved-aside programs that were still running then, and staging
/// folders a stopped run left behind.
fn clear_leftovers(root: &Path) {
    for folder in [root.to_path_buf(), root.join("versions")] {
        for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with(".replaced-") || name.starts_with(".staging-") {
                let path = entry.path();
                let _ = fs::remove_dir_all(&path).or_else(|_| fs::remove_file(&path));
            }
        }
    }
}

fn nonce() -> String {
    format!("{}", ReleaseBundleId::new()).to_lowercase()
}

/// Installs the release according to `plan`. `program` is this setup program, whose bytes without
/// the release become the installation's uninstaller when the release names no setup program.
pub fn install(
    host: &dyn Host,
    program: &Path,
    archive: &mut Archive,
    release: &Release,
    plan: &Plan,
    options: &Options,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<()> {
    install_and_hold(host, program, archive, release, plan, options, progress).map(drop)
}

/// Quiet mode keeps the same reservation until its optional data and location changes finish.
pub fn install_and_hold(
    host: &dyn Host,
    program: &Path,
    archive: &mut Archive,
    release: &Release,
    plan: &Plan,
    options: &Options,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<aura_windows_platform::installer::InstallationGuard> {
    let guard = reserve_installation(&plan.root)?;
    install_reserved(host, program, archive, release, plan, options, progress, None)?;
    Ok(guard)
}

/// The interactive owner holds both installation reservations through an optional relocation.
#[allow(clippy::too_many_arguments)]
pub(crate) fn install_reserved(
    host: &dyn Host,
    program: &Path,
    archive: &mut Archive,
    release: &Release,
    plan: &Plan,
    options: &Options,
    progress: &mut dyn FnMut(u64, u64),
    meeting: Option<&crate::coordination::Meeting>,
) -> Result<()> {
    let root = &plan.root;
    ensure!(plan.kind != Kind::Relocate, "moving an installation installs nothing");
    if let Some(meeting) = meeting {
        meeting.target.recheck(host)?;
        crate::coordination::released(host, plan, release, &meeting.target)?;
    } else if !options.while_running {
        ensure_not_running(host, root)?;
    }
    aura_launcher::replacement::recover(root)?;
    let namespace = &release.manifest.bundle_namespace;
    if plan.kind == Kind::Fresh {
        ensure!(
            !root.exists() || fs::read_dir(root)?.next().is_none(),
            "安装目标已改变，请重新选择空目录。"
        );
    } else {
        let installed = read_install_state(root)?;
        ensure!(
            installed.release_descriptor.bundle_namespace == *namespace
                && marker::is_installation_of(root, namespace),
            "安装标识已改变。"
        );
        ensure!(
            installed.pending.is_none()
                || (options.while_running && installed.pending.as_ref() == Some(&release.version)),
            "已有版本等待试运行。请先启动 Aura 完成上次更新。"
        );
        if let Kind::Upgrade { from } | Kind::Downgrade { from } = &plan.kind {
            ensure!(*from == installed.active, "已安装版本改变，请重新确认。");
        }
        let locations = aura_data_location::Locations::resolve(
            &host.roots()?,
            namespace,
            &aura_data_location::InstallCopy::of(&installed),
        )?;
        ensure!(
            !locations.fixed_root.join(aura_data_move::JOURNAL_FILE).try_exists()?,
            "还有数据移动操作没有完成。请先启动 Aura 完成或撤销移动后再安装。"
        );
    }
    let state = match &plan.kind {
        Kind::Fresh => ActiveInstallState {
            active: release.version.clone(),
            release_descriptor: release.descriptor.clone(),
            previous: None,
            pending: None,
            last_known_good: Some(release.version.clone()),
            data_location: None,
        },
        Kind::Repair => {
            let mut state = read_install_state(root)?;
            ensure!(
                state.active == release.version
                    && state.release_descriptor.bundle_namespace == *namespace,
                "the installation no longer matches this repair"
            );
            state.release_descriptor = release.descriptor.clone();
            state
        }
        Kind::Relocate => read_install_state(root)?,
        Kind::Upgrade { .. } | Kind::Downgrade { .. } => {
            let mut state = read_install_state(root)?;
            state.pending = Some(release.version.clone());
            state
        }
    };
    // A folder the user chose gets the default place's permissions before anything is in it.
    if plan.kind == Kind::Fresh && *root != host.default_root(namespace)? {
        private_folder::make(root)
            .with_context(|| format!("cannot set the permissions of {}", root.display()))?;
    }
    clear_leftovers(root);
    fs::create_dir_all(root.join("versions"))?;
    let staging = root.join(format!(".staging-{}", nonce()));
    let result = (|| -> Result<()> {
        payload::extract(archive, &staging, progress)?;
        let version_folder = root.join("versions").join(&release.version);
        let source = resolve_version(&staging, &release.version, Some(&release.descriptor))
            .context(Refusal::FilesMismatch)?;
        let named = |kind| {
            source
                .manifest
                .components
                .iter()
                .find(|component| component.kind == kind)
                .map(|component| source.directory.join(&component.relative_path))
        };
        let launcher =
            named(BuildComponentKind::Launcher).context("the release has no launcher")?;
        fs::copy(launcher, staging.join(LAUNCHER))?;
        if let Some(setup) = named(BuildComponentKind::Setup) {
            fs::copy(setup, staging.join(UNINSTALLER))?;
        } else {
            fs::write(staging.join(UNINSTALLER), payload::program_without_release(program)?)?;
        }
        if let Some(meeting) = meeting {
            meeting.target.recheck(host)?;
            crate::coordination::released(host, plan, release, &meeting.target)?;
        } else {
            if !options.while_running {
                ensure_not_running(host, root)?;
            }
            stop_relays(host, &version_folder)?;
        }
        marker::write(root, namespace)?;
        aura_launcher::replacement::publish(
            root,
            &staging,
            &release.version,
            &state,
            &release.descriptor,
        )
        .map_err(|error| in_use(host, &version_folder, error))
    })();
    let _ = fs::remove_dir_all(&staging);
    result?;
    remove_unkept_versions(root, &state);
    register::shortcuts(host, root, namespace, options.desktop_shortcut)?;
    register::entry(host, root, namespace, &release.version)?;
    Ok(())
}

/// Applies an update package to the installation at `root` while Aura runs from it: the package
/// must be a newer version of the same installation, and it waits as a trial for the next start.
pub fn apply_update(
    host: &dyn Host,
    program: &Path,
    root: &Path,
    package: &Path,
) -> Result<Release> {
    let installed = read_install_state(root)?;
    let mut archive = payload::open_package(package)?;
    let release = read_release(&mut archive)?;
    ensure!(
        release.manifest.bundle_namespace == installed.release_descriptor.bundle_namespace,
        "this update belongs to another Aura installation"
    );
    ensure!(
        compare(&release.version, &installed.active) == std::cmp::Ordering::Greater,
        "Aura {} is not newer than the installed {}",
        release.version,
        installed.active
    );
    let plan = Plan { root: root.to_path_buf(), kind: Kind::Upgrade { from: installed.active } };
    install(
        host,
        program,
        &mut archive,
        &release,
        &plan,
        &Options { desktop_shortcut: false, while_running: true },
        &mut |_, _| {},
    )?;
    Ok(release)
}

/// Lets the previous version wait as a trial for the next start.
pub fn roll_back(root: &Path) -> Result<String> {
    let _guard = reserve_installation(root)?;
    aura_launcher::replacement::recover(root)?;
    let state = read_install_state(root)?;
    ensure!(state.pending.is_none(), "已有版本等待试运行。");
    let back = aura_launcher::roll_back(&state).context(Refusal::NoPreviousVersion)?;
    resolve_version(root, back.pending.as_deref().unwrap_or_default(), None)
        .context(Refusal::PreviousIncomplete)?;
    write_install_state(root, &back)?;
    Ok(back.pending.unwrap_or_default())
}
