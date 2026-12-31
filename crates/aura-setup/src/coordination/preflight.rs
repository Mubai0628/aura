use super::identity::Target;
use crate::{
    host::Host,
    install::{self, FolderInUse, Kind, Plan, Release, UNINSTALLER},
    payload::{self, Archive, ICON, LAUNCHER},
};
use anyhow::{Context, Result, ensure};
use aura_domain_common::ReleaseBundleId;
use aura_windows_platform::{free_disk_space, inspect_existing_path};
use std::{fs, os::windows::fs::OpenOptionsExt, path::Path};

pub(crate) fn check_space(available: u64, bytes: u64) -> Result<()> {
    let required = bytes.saturating_add(bytes / 10).saturating_add(1 << 30);
    ensure!(
        available >= required,
        "磁盘空间不足，安装和回退至少需要 {} MB，剩余 {} MB。",
        required.div_ceil(1 << 20),
        available / (1 << 20)
    );
    Ok(())
}

/// Exercise writing and unpacking, verify every declared component, and reserve enough space for
/// the launcher's worst-case store copy. No migration runs while another writer may be alive.
pub(crate) fn preflight(
    archive: &mut Archive,
    release: &Release,
    plan: &Plan,
    target: &Target,
) -> Result<()> {
    let backup = if matches!(plan.kind, Kind::Upgrade { .. }) {
        aura_launcher::backup_space(&target.data)?
    } else {
        0
    };
    let same_disk = inspect_existing_path(&target.root, true)?.identity.volume_serial_number
        == inspect_existing_path(&target.data, true)?.identity.volume_serial_number;
    let required = if same_disk {
        release.size.bytes.saturating_add(backup)
    } else {
        if backup != 0 {
            check_space(free_disk_space(&target.data)?, backup)?;
        }
        release.size.bytes
    };
    check_space(free_disk_space(&plan.root)?, required)?;
    let staging = plan.root.join(format!(".staging-verify-{}", ReleaseBundleId::new()));
    fs::create_dir(&staging).context("无法写入安装目录。")?;
    let result = payload::extract(archive, &staging, &mut |_, _| {})
        .and_then(|_| {
            aura_launcher::resolve_version(&staging, &release.version, Some(&release.descriptor))
        })
        .context(install::Refusal::FilesMismatch);
    fs::remove_dir_all(&staging).context("无法释放安装预检文件。")?;
    result?;
    Ok(())
}

fn require_released(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        !meta.is_symlink() && !inspect_existing_path(path, false)?.is_reparse_point,
        "安装目标含有链接，无法确认文件身份。"
    );
    if meta.is_dir() {
        for entry in fs::read_dir(path)? {
            require_released(&entry?.path())?;
        }
    } else {
        fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(path)
            .with_context(|| FolderInUse { folder: path.to_path_buf(), programs: Vec::new() })?;
    }
    Ok(())
}

pub(crate) fn released(
    host: &dyn Host,
    plan: &Plan,
    release: &Release,
    target: &Target,
) -> Result<()> {
    let running = host.running_in(&plan.root)?;
    if !running.is_empty() {
        return Err(install::AuraIsRunning(running).into());
    }
    for path in [
        plan.root.join("versions").join(&release.version),
        plan.root.join(LAUNCHER),
        plan.root.join(UNINSTALLER),
        plan.root.join(ICON),
        plan.root.join("active.json"),
    ]
    .into_iter()
    .chain(aura_launcher::backup_sources(&target.data))
    {
        if path.try_exists()? {
            require_released(&path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod installer_exit {
    use super::*;
    #[test]
    fn insufficient_space_and_a_held_file_are_both_blockers() {
        assert!(check_space(1024, 1 << 20).is_err());
        assert!(check_space(2 << 30, 1 << 20).is_ok());
        let root = tempfile::tempdir().expect("temporary install");
        let path = root.path().join("version");
        fs::write(&path, b"active").expect("install");
        let held = fs::File::open(&path).expect("independent reader");
        let error = require_released(root.path()).expect_err("reader still owns the file");
        assert!(error.is::<FolderInUse>());
        assert_eq!(fs::read(&path).expect("unchanged"), b"active");
        drop(held);
        require_released(root.path()).expect("release confirmed");
    }
}
