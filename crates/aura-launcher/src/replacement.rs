//! Recovery journal for the setup program's publication. It contains identities, not paths.
//! Only the fixed installation entries below ever move. Data directories and credentials are
//! outside this transaction. Caller holds this root's installation reservation.
use crate::{install_state, version::validate_version_segment};
use anyhow::{Context, Result, bail, ensure};
use aura_domain_common::ReleaseBundleId;
use aura_runtime_contract::{ActiveInstallState, ReleaseDescriptor};
use aura_windows_platform::inspect_existing_path;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub const RECORD: &str = ".aura-replacement.v1.json";

#[cfg(test)]
mod tests;

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Identity {
    volume: u64,
    file: [u8; 16],
}

fn identity(path: &Path) -> Result<Option<Identity>> {
    let info = match inspect_existing_path(path, false) {
        Ok(info) => info,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    ensure!(!info.is_reparse_point && !info.delete_pending, "安装目标包含链接或正在删除。");
    Ok(Some(Identity { volume: info.identity.volume_serial_number, file: info.identity.file_id }))
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Slot {
    before: Option<Identity>,
    next: Identity,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    schema: u8,
    root: Identity,
    nonce: ReleaseBundleId,
    version: String,
    before: Option<String>,
    next: String,
    slots: Vec<Slot>,
}

fn digest(state: &ActiveInstallState) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(state)?)))
}

fn pointer(root: &Path) -> Result<Option<String>> {
    if !root.join("active.json").try_exists()? {
        return Ok(None);
    }
    digest(&install_state::read(root)?).map(Some)
}

fn entries(version: &str) -> Result<[PathBuf; 4]> {
    validate_version_segment(version)?;
    Ok([
        Path::new("versions").join(version),
        "AuraLauncher.exe".into(),
        "Uninstall Aura.exe".into(),
        "Aura.ico".into(),
    ])
}

impl Record {
    fn backup(&self, root: &Path, index: usize) -> PathBuf {
        root.join(format!(".replaced-{}-{index}", self.nonce))
    }

    fn restore(&self, root: &Path, names: &[PathBuf]) -> Result<()> {
        for (index, slot) in self.slots.iter().enumerate().rev() {
            let file = root.join(&names[index]);
            let backup = self.backup(root, index);
            let current = identity(&file)?;
            if current == slot.before {
                continue;
            }
            ensure!(
                identity(&backup)? == slot.before,
                "安装备份发生变化。请保留原目录，检查安装记录后重试。"
            );
            if let Some(current) = current {
                ensure!(current == slot.next, "安装目标被另一个程序更改。已保留安装备份。");
                let aside = root.join(format!(".staging-rejected-{}-{index}", self.nonce));
                fs::rename(&file, &aside)?;
            }
            if slot.before.is_some() {
                fs::rename(backup, file)?;
            }
        }
        Ok(())
    }

    fn validate(&self, root: &Path) -> Result<[PathBuf; 4]> {
        ensure!(
            self.schema == 1
                && (3..=4).contains(&self.slots.len())
                && identity(root)?.as_ref() == Some(&self.root)
                && identity(&root.join("versions"))?.is_some(),
            "安装记录与目标目录不匹配。"
        );
        entries(&self.version)
    }
}

/// Reconcile a previous interruption before any staging cleanup or version selection.
pub fn recover(root: &Path) -> Result<()> {
    let path = root.join(RECORD);
    if !path.try_exists()? {
        return Ok(());
    }
    ensure!(
        identity(&path)?.is_some() && fs::metadata(&path)?.len() < 8192,
        "无法验证安装记录，请保留现有文件。"
    );
    let record: Record = serde_json::from_slice(&fs::read(&path)?)?;
    let names = record.validate(root)?;
    let state = pointer(root)?;
    if state == record.before {
        record.restore(root, &names)?;
    } else if state.as_ref() == Some(&record.next) {
        for (name, slot) in names.iter().zip(&record.slots) {
            ensure!(
                identity(&root.join(name))?.as_ref() == Some(&slot.next),
                "版本指针与已写入的文件不匹配，请保留安装备份。"
            );
        }
    } else {
        bail!("安装期间版本指针发生变化，已保留安装备份。");
    }
    fs::remove_file(path)?;
    Ok(())
}

fn stage(root: &Path, staging: &Path, version: &str, state: &ActiveInstallState) -> Result<Record> {
    let names = entries(version)?;
    let count = if staging.join("Aura.ico").try_exists()? { 4 } else { 3 };
    let mut slots = Vec::with_capacity(count);
    for name in names.iter().take(count) {
        slots.push(Slot {
            before: identity(&root.join(name))?,
            next: identity(&staging.join(name))?.context("安装文件不完整。")?,
        });
    }
    let record = Record {
        schema: 1,
        root: identity(root)?.context("安装目录已改变。")?,
        nonce: ReleaseBundleId::new(),
        version: version.to_owned(),
        before: pointer(root)?,
        next: digest(state)?,
        slots,
    };
    record.validate(root)?;
    let path = root.join(RECORD);
    ensure!(!path.try_exists()?, "另一次安装尚未完成。");
    install_state::replace(&path, &serde_json::to_vec(&record)?)?;
    Ok(record)
}

/// Publish the checked version and all named programs before advancing the version pointer.
pub fn publish(
    root: &Path,
    staging: &Path,
    version: &str,
    state: &ActiveInstallState,
    descriptor: &ReleaseDescriptor,
) -> Result<()> {
    let record = stage(root, staging, version, state)?;
    let result = (|| -> Result<()> {
        for (index, (name, slot)) in entries(version)?.iter().zip(&record.slots).enumerate() {
            let destination = root.join(name);
            ensure!(identity(&destination)? == slot.before, "安装目标已被更改。");
            if slot.before.is_some() {
                fs::rename(&destination, record.backup(root, index))
                    .with_context(|| format!("无法替换 {}", destination.display()))?;
            }
            fs::rename(staging.join(name), &destination)
                .with_context(|| format!("无法写入 {}", destination.display()))?;
            ensure!(identity(&destination)?.as_ref() == Some(&slot.next), "安装文件已改变。");
        }
        crate::resolve_version(root, version, Some(descriptor))?;
        ensure!(pointer(root)? == record.before, "版本指针已改变。");
        install_state::write(root, state)?;
        fs::remove_file(root.join(RECORD))?;
        Ok(())
    })();
    if let Err(error) = result {
        recover(root).context("无法还原安装文件，请保留安装目录后重试。")?;
        return Err(error);
    }
    for (index, slot) in record.slots.iter().enumerate() {
        if slot.before.is_some() {
            let old = record.backup(root, index);
            // A running updater can still have the old launcher or uninstaller mapped.
            let _ = if index == 0 { fs::remove_dir_all(old) } else { fs::remove_file(old) };
        }
    }
    Ok(())
}
