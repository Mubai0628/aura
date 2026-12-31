//! Read the original individual receipts in place. The protected name, file
//! identity, and envelope must agree before revising or reclaiming an old receipt.
use super::*;
use crate::{codec, vault};
use std::io::{Read, Write};

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Entry {
    pub path: PathBuf,
    pub session: SessionId,
    pub turn: Option<TurnTaskId>,
    pub at: u64,
    pub bytes: u64,
    pub charge: u64,
}

fn title(path: &Path) -> Option<&str> {
    path.file_stem()?.to_str()
}

pub(super) fn list(root: &Path, session: SessionId) -> Result<Vec<Entry>> {
    let dir = root.join(session.to_string());
    if !dir.try_exists()? {
        return Ok(vec![]);
    }
    let _held = vault::folder(&dir, false)?;
    let mut files = vec![];
    for e in std::fs::read_dir(&dir)? {
        let file = e?;
        let path = file.path();
        let suffix = path.extension().and_then(|s| s.to_str());
        if !matches!(suffix, Some("sealed" | "tmp")) {
            continue;
        }
        ensure!(
            file.file_type()?.is_file() && vault::ordinary_file(&path)?,
            "checkpoint.untrusted_entry"
        );
        let meta = file.metadata()?;
        let bytes = meta.len();
        let at = meta.modified()?.duration_since(std::time::UNIX_EPOCH)?.as_secs();
        let charge = title(&path)
            .and_then(|s| s.rsplit_once("-q"))
            .and_then(|(_, n)| n.parse::<u64>().ok())
            .unwrap_or(0)
            .max(bytes);
        let turn = title(&path)
            .and_then(|s| s.split_once('-'))
            .and_then(|(t, _)| t.parse().ok())
            .filter(|_| suffix == Some("sealed"));
        files.push(Entry { path, session, turn, at, bytes, charge });
    }
    files.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

pub(super) fn inventory(root: &Path) -> Result<Vec<Entry>> {
    let mut entries = vec![];
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        if let Some(session) = entry.file_name().to_str().and_then(|s| s.parse::<SessionId>().ok())
        {
            entries.extend(list(root, session)?);
        }
    }
    Ok(entries)
}

impl Ledger {
    pub(super) fn dir(&self) -> PathBuf {
        self.root.join(self.session.to_string())
    }

    fn owner(&self, path: &Path) -> Result<String> {
        ensure!(path.parent() == Some(self.dir().as_path()), "checkpoint.wrong_profile");
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| anyhow::anyhow!("checkpoint.bad_legacy_name"))?;
        Ok(format!("aura-checkpoint-v1/{}/{}/{name}", self.workspace, self.session))
    }

    pub(super) fn legacy_read(&self, path: &Path) -> Result<Record> {
        let _held = vault::folder(&self.dir(), false)?;
        ensure!(vault::ordinary_file(path)?, "checkpoint.lost_legacy");
        let mut data = vec![];
        std::fs::File::open(path)?.take(codec::MAX_SEALED as u64 + 1).read_to_end(&mut data)?;
        let raw = codec::open_v1(&data, &self.owner(path)?, codec::MAX_SEALED)?;
        let record: Record = serde_json::from_slice(&raw)?;
        ensure!(
            title(path).is_some_and(|s| s.starts_with(&format!("{}-", record.turn))),
            "checkpoint.bad_legacy_turn"
        );
        Ok(record)
    }

    /// Only rollback markers on an existing legacy plan need a write.
    pub(super) fn legacy_update(&self, path: &Path, value: &Record) -> Result<()> {
        let held = vault::folder(&self.dir(), false)?;
        let bytes = codec::seal_v1(&serde_json::to_vec(value)?, &self.owner(path)?)?;
        ensure!(vault::ordinary_file(path)?, "checkpoint.lost_legacy");
        let directory = std::fs::canonicalize(self.dir())?;
        let destination =
            directory.join(path.file_name().ok_or_else(|| anyhow::anyhow!("checkpoint.no_name"))?);
        let temp = directory.join(format!("{}.tmp", EventId::new()));
        let mut file = std::fs::File::create_new(&temp)?;
        let outcome = (|| -> Result<()> {
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            held.recheck()?;
            aura_windows_platform::atomic_replace_file(&temp, &destination)?;
            Ok(())
        })();
        if outcome.is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        outcome
    }
}

pub(super) fn forget(root: &Path, session: SessionId) -> Result<()> {
    let dir = root.join(session.to_string());
    if !dir.try_exists()? {
        return Ok(());
    }
    let held = vault::folder(&dir, false)?;
    for entry in std::fs::read_dir(&dir)? {
        let file = entry?;
        let path = file.path();
        ensure!(
            file.file_type()?.is_file()
                && matches!(path.extension().and_then(|e| e.to_str()), Some("sealed" | "tmp"))
                && vault::ordinary_file(&path)?,
            "checkpoint.unexpected_item"
        );
        std::fs::remove_file(path)?;
    }
    drop(held);
    std::fs::remove_dir(dir)?;
    Ok(())
}
