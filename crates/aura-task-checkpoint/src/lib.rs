//! Verified per-operation file receipts. Never touch the real index, refs or Git object store.
#![forbid(unsafe_code)]
mod catalog;
pub use catalog::{Inventory, Plan};
mod codec;
mod disk;
mod legacy;
mod objects;
mod policy;
mod publication;
mod receipts;
mod vault;
pub use disk::forget;
mod review;
mod snapshots;
use anyhow::{Result, ensure};
use aura_domain_common::*;
use aura_fs_tools::{CheckpointInput, CheckpointTarget, CommitCheckpoint, PrepareCheckpoint};
use aura_git_service::git::{GitFileCheckpoint, GitReader};
use aura_workspace::SecurePathResolver;
use serde::{Deserialize, Serialize};
use snapshots::Snapshot;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};

#[derive(Clone)]
pub struct Ledger {
    root: PathBuf,
    session: SessionId,
    workspace: WorkspaceId,
    expected: std::collections::BTreeSet<SecurityOperationId>,
}

#[derive(Serialize, Deserialize, Clone)]
struct Change {
    path: WorkspacePath,
    git: Option<GitFileCheckpoint>,
    before: Option<Snapshot>,
    expected: Option<ContentHash>,
    after: Option<Snapshot>,
    reason: Option<String>,
    rollback: Option<Rollback>,
}

#[derive(Serialize, Deserialize, Clone)]
struct Rollback {
    revision: String,
    desired: Option<ContentHash>,
    verified: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    transition: Option<FileTransition>,
}

/// File publication can replace an object even when it restores the original
/// bytes. Keep the verified identity and hashes, never a second plaintext copy.
#[derive(Serialize, Deserialize, Clone)]
struct FileTransition {
    reapply: bool,
    source: Option<ContentHash>,
    source_id: Option<FileIdentity>,
    result_id: Option<FileIdentity>,
}

impl Rollback {
    fn reapplying(&self) -> bool {
        self.transition.as_ref().is_some_and(|step| step.reapply)
    }
}

#[derive(Serialize, Deserialize)]
struct Record {
    turn: TurnTaskId,
    operation: SecurityOperationId,
    scope: FileIdentity,
    changes: Vec<Change>,
    completed: bool,
}

impl Record {
    fn settled(&self) -> bool {
        self.completed
            && self.changes.iter().all(|c| {
                // A verified deletion has an explicit absent snapshot. A missing
                // postimage after capturing a preimage means publication is uncertain.
                (c.before.is_none() || c.after.is_some())
                    && c.rollback.as_ref().is_none_or(|mark| mark.verified)
            })
    }
}

impl Ledger {
    pub fn new(database: &Path, session: SessionId, workspace: WorkspaceId) -> Self {
        Self {
            root: database.with_file_name("task-checkpoints"),
            session,
            workspace,
            expected: Default::default(),
        }
    }

    pub fn expecting(mut self, operations: Vec<SecurityOperationId>) -> Self {
        self.expected = operations.into_iter().collect();
        self
    }

    /// Record inside admission. Neither credentials nor a script's arbitrary effects can be
    /// recovered by copying everything modified between two timestamps.
    pub fn observer(self, turn: TurnTaskId, operation: SecurityOperationId) -> PrepareCheckpoint {
        Arc::new(move |resolver, targets| {
            self.capture(resolver, targets, turn, operation).map_err(|error| {
                if error.is::<disk::CapacityReached>() {
                    "checkpoint.quota: 文件回退空间已满，本次未写入文件。请到设置 → 存储管理检查点后重试。".into()
                } else {
                    "checkpoint.not_saved: 无法安全保存本次修改前的文件。请检查数据目录权限和剩余空间。".into()
                }
            })
        })
    }

    fn capture(
        &self,
        resolver: &SecurePathResolver,
        targets: &[CheckpointTarget<'_>],
        turn: TurnTaskId,
        operation: SecurityOperationId,
    ) -> Result<CommitCheckpoint> {
        ensure!(resolver.workspace_id() == self.workspace, "checkpoint.workspace_changed");
        resolver.verify_root_identity()?;
        if !resolver.canonical_root().join(".git").try_exists()? {
            return Ok(Box::new(|_| Ok(())));
        }
        let scope = resolver.root_identity();
        let git = GitReader::open(resolver.canonical_root(), Arc::new(AtomicBool::new(false)));
        let mut changes = Vec::new();
        let mut output_bytes = 0_usize;
        for target in targets {
            let mut item = Change {
                path: target.path.clone(),
                git: None,
                before: None,
                after: None,
                expected: target.after.clone(),
                reason: None,
                rollback: None,
            };
            if target.directory
                || !snapshots::eligible(&target.path)
                || matches!(target.input, CheckpointInput::Source(path) if !snapshots::eligible(path))
            {
                item.reason = Some("目录或敏感路径未保留副本。".into());
            } else if let Ok(baseline) = git
                .as_ref()
                .map_err(|_| ())
                .and_then(|g| g.checkpoint(&target.path).map_err(|_| ()))
            {
                item.git = Some(baseline);
                let matches_source = |snapshot: &Snapshot| match target.input {
                    CheckpointInput::Recycle(id) => snapshot.id.as_ref() == Some(id),
                    _ => snapshot.hash() == target.before,
                };
                match snapshots::read(resolver, &target.path) {
                    Ok(snapshot) if matches_source(&snapshot) => {
                        match snapshots::projected_bytes(resolver, target) {
                            Ok(bytes) => {
                                output_bytes = output_bytes.saturating_add(bytes);
                                item.before = Some(snapshot);
                            }
                            Err(_) => {
                                item.reason = Some("无法安全保留写后副本，请人工核对。".into())
                            }
                        }
                    }
                    Ok(_) => anyhow::bail!("checkpoint.before_changed"),
                    Err(_) => item.reason = Some("文件过大、含敏感内容或无法验证原始字节。".into()),
                }
            } else {
                item.reason = Some("无法确认仓库、工作树或索引状态。".into());
            }
            changes.push(item);
        }
        let mut record = Record { turn, operation, scope, changes, completed: false };
        let publication = publication::Pending::new(self, self.reserve(&record, output_bytes)?);
        // Ordinary writes check their expected hash at publication. A recycle
        // must still refer to the same bytes after capturing the receipt.
        for (target, change) in targets.iter().zip(&record.changes) {
            if matches!(target.input, CheckpointInput::Recycle(_))
                && let Some(before) = &change.before
            {
                ensure!(
                    snapshots::read(resolver, &change.path)? == *before,
                    "checkpoint.before_changed"
                );
            }
        }
        Ok(Box::new(move |resolver| {
            for item in &mut record.changes {
                if item.reason.is_some() {
                    continue;
                }
                match snapshots::read(resolver, &item.path) {
                    Ok(snapshot) if snapshot.hash() == item.expected => item.after = Some(snapshot),
                    _ => item.reason = Some("写后内容与操作记录不符，请人工核对。".into()),
                }
            }
            record.completed = true;
            publication.complete(&record).map_err(|_| {
                "checkpoint.after_unconfirmed: 文件已写入，回退记录未能确认。请核对文件。"
                    .to_owned()
            })
        }))
    }
}
