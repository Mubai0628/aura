use super::*;
use aura_agent_domain::{
    AgentChangeEntry, AgentChangeKind as Kind, AgentChangePreview, AgentChangeRestore,
};
use aura_fs_tools::FsToolService;
use aura_workspace_domain::{
    FsDeleteRequest, FsExpectedState, FsMutationDisposition, FsWriteFileRequest,
    WorkspaceFileTarget,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
mod compare;
mod history;
use history::FileHistory;

// Serialize overlapping desktop windows' restore claims. The filesystem's own path barrier
// and expected hash remain the write authority when another program edits during preview.
static CLAIM: Mutex<()> = Mutex::new(());

struct Row {
    change: Change,
    origin: (disk::Receipt, usize),
    current: Option<Snapshot>,
    target: Option<Snapshot>,
    entry: AgentChangeEntry,
}

struct Plan {
    rows: Vec<Row>,
    preview: AgentChangePreview,
}

impl Ledger {
    fn plan(
        &self,
        resolver: &SecurePathResolver,
        turns: &[TurnTaskId],
        gaps: &[String],
    ) -> Result<Plan> {
        ensure!(self.workspace == resolver.workspace_id(), "checkpoint.foreign_workspace");
        resolver.verify_root_identity()?;
        let mut missing = self.expected.clone();
        let mut groups = BTreeMap::<WorkspacePath, FileHistory>::new();
        let mut hash = blake3::Hasher::new();
        hash.update(self.session.to_string().as_bytes());
        hash.update(&serde_json::to_vec(turns)?);
        let mut git = None;
        self.visit(turns, |slot, record| {
            ensure!(record.scope == resolver.root_identity(), "checkpoint.scope_changed");
            missing.remove(&record.operation);
            hash.update(&serde_json::to_vec(&record)?);
            for (index, mut item) in record.changes.into_iter().enumerate() {
                if !record.completed {
                    item.reason = Some("写入回执缺失，请人工核实现场。".into());
                }
                let row = Row::from_change(item, (slot.clone(), index));
                match groups.entry(row.entry.path.clone()) {
                    std::collections::btree_map::Entry::Occupied(mut path) => {
                        path.get_mut().push(record.turn, row);
                    }
                    std::collections::btree_map::Entry::Vacant(path) => {
                        path.insert(FileHistory::new(record.turn, row));
                    }
                }
            }
            Ok(())
        })?;
        if !groups.is_empty() {
            git = GitReader::open(resolver.canonical_root(), Arc::new(AtomicBool::new(false))).ok();
        }
        let mut rows = groups.into_values().map(FileHistory::finish).collect::<Vec<_>>();
        let mut changes = Vec::new();
        let mut remaining = 128 * 1024usize;
        for row in &mut rows {
            row.compare(resolver, git.as_ref());
            hash.update(&serde_json::to_vec(&row.current)?);
            hash.update(&serde_json::to_vec(&row.entry)?);
            if row.entry.diff.len() > remaining {
                row.entry.diff = "差异过长，请在文件页核对。".into();
            }
            remaining = remaining.saturating_sub(row.entry.diff.len());
            changes.push(row.entry.clone());
        }
        let mut gaps = gaps.to_vec();
        if !missing.is_empty() {
            gaps.push("部分文件操作没有检查点。非 Git 工作区、记录已过期或未实际写入的操作，请按执行记录核对。".into());
        }
        hash.update(&serde_json::to_vec(&missing)?);
        Ok(Plan {
            rows,
            preview: AgentChangePreview {
                revision: hash.finalize().to_hex().to_string(),
                entries: changes,
                gaps,
                review: None,
            },
        })
    }

    pub fn preview(
        &self,
        resolver: &SecurePathResolver,
        turns: &[TurnTaskId],
        gaps: &[String],
    ) -> Result<AgentChangePreview> {
        Ok(self.plan(resolver, turns, gaps)?.preview)
    }

    fn mark(&self, row: &Row, revision: &str, published: Option<&Snapshot>) -> Result<()> {
        let (file, index) = &row.origin;
        self.amend(file, |record| {
            let item = record
                .changes
                .get_mut(*index)
                .ok_or_else(|| anyhow::anyhow!("checkpoint.no_record"))?;
            ensure!(item.path == row.entry.path, "checkpoint.path_changed");
            let current =
                row.current.as_ref().ok_or_else(|| anyhow::anyhow!("checkpoint.no_postimage"))?;
            item.rollback = Some(Rollback {
                revision: revision.into(),
                desired: row.target.as_ref().and_then(Snapshot::hash),
                verified: published.is_some(),
                transition: Some(FileTransition {
                    reapply: row.entry.can_reapply,
                    source: current.hash(),
                    source_id: current.id.clone(),
                    result_id: published.and_then(|s| s.id.clone()),
                }),
            });
            Ok(())
        })
    }

    pub fn restore(
        &self,
        resolver: &SecurePathResolver,
        fs: &FsToolService,
        turns: &[TurnTaskId],
        gaps: &[String],
        input: &AgentChangeRestore,
    ) -> Result<AgentChangePreview> {
        let _guard = CLAIM.try_lock().map_err(|_| anyhow::anyhow!("checkpoint.busy"))?;
        let anchor = if input.since_user_event_id.is_some() {
            ensure!(
                !input.reapply && input.confirmed_through.as_ref() == turns.last(),
                "checkpoint.wrong_range"
            );
            turns.first()
        } else {
            turns.last()
        };
        ensure!(
            input.session_id == self.session && anchor == Some(&input.turn_task_id),
            "checkpoint.wrong_task"
        );
        ensure!(!input.paths.is_empty(), "checkpoint.invalid_selection");
        let plan = self.plan(resolver, turns, gaps)?;
        ensure!(plan.preview.revision == input.revision, "checkpoint.stale");
        ensure!(input.paths.len() <= plan.rows.len(), "checkpoint.invalid_selection");
        let selected = input.paths.iter().collect::<BTreeSet<_>>();
        ensure!(selected.len() == input.paths.len(), "checkpoint.invalid_selection");
        let mut rows =
            plan.rows.iter().filter(|r| selected.contains(&r.entry.path)).collect::<Vec<_>>();
        ensure!(
            rows.len() == selected.len()
                && rows.iter().all(|r| if input.reapply {
                    r.entry.can_reapply
                } else {
                    r.entry.can_restore
                }),
            "checkpoint.conflict"
        );
        // Restore original contents before removing new files. If a rename or a
        // split cannot be undone, its replacement must remain available for review.
        rows.sort_by_key(|row| row.target.as_ref().is_some_and(|image| image.text.is_none()));
        for row in &rows {
            self.mark(row, &input.revision, None)?;
        }
        for row in rows {
            let current =
                row.current.as_ref().ok_or_else(|| anyhow::anyhow!("checkpoint.no_postimage"))?;
            let target =
                row.target.as_ref().ok_or_else(|| anyhow::anyhow!("checkpoint.no_preimage"))?;
            let git = GitReader::open(resolver.canonical_root(), Arc::new(AtomicBool::new(false)))?
                .checkpoint(&row.entry.path)?;
            if !row.change.git.as_ref().is_some_and(|g| g.same_base(&git))
                || snapshots::read(resolver, &row.entry.path)? != *current
            {
                break;
            }
            // If a previous attempt died in the write/receipt gap, verify the result without
            // issuing the write a second time.
            if target.text != current.text
                && self.publish(fs, &row.entry.path, current, target).is_err()
            {
                break;
            }
            let published = snapshots::read(resolver, &row.entry.path)?;
            if published.text != target.text {
                break;
            }
            self.mark(row, &input.revision, Some(&published))?;
        }
        self.preview(resolver, turns, gaps)
    }

    fn publish(
        &self,
        fs: &FsToolService,
        path: &WorkspacePath,
        current: &Snapshot,
        desired: &Snapshot,
    ) -> Result<()> {
        let expected = current
            .hash()
            .map_or(FsExpectedState::Absent, |hash| FsExpectedState::FileHash { hash });
        let target = WorkspaceFileTarget { path: path.clone() };
        let result = if let Some(text) = &desired.text {
            let decoded = aura_workspace::decode_text(text.as_bytes())?;
            ensure!(
                aura_workspace::encode_text(&decoded.text, decoded.encoding, decoded.line_ending)?
                    == text.as_bytes(),
                "checkpoint.encoding_changed"
            );
            fs.write_file(
                FsWriteFileRequest {
                    workspace_id: self.workspace,
                    session_id: self.session,
                    target,
                    content: decoded.text,
                    expected,
                    encoding: Some(decoded.encoding),
                    line_ending: Some(decoded.line_ending),
                },
                CorrelationId::new(),
            )?
        } else {
            fs.delete(
                FsDeleteRequest {
                    workspace_id: self.workspace,
                    session_id: self.session,
                    target,
                    expected,
                    recursive: false,
                },
                CorrelationId::new(),
            )?
        };
        ensure!(result.disposition == FsMutationDisposition::Applied, "checkpoint.deferred");
        Ok(())
    }
}

impl Row {
    fn from_change(change: Change, origin: (disk::Receipt, usize)) -> Self {
        let entry = AgentChangeEntry {
            path: change.path.clone(),
            kind: Kind::Conflict,
            can_restore: false,
            can_reapply: false,
            keeps_edits: false,
            had_changes: change.git.as_ref().is_some_and(|g| {
                g.modified || !g.tracked && change.before.as_ref().is_some_and(|s| s.id.is_some())
            }),
            diff: String::new(),
            reason: None,
        };
        Self { change, origin, current: None, target: None, entry }
    }
}

fn reverse(before: &Snapshot, after: &Snapshot, current: &Snapshot) -> Option<Snapshot> {
    if current == after || current.text == before.text {
        return Some(before.clone());
    }
    if current.id != after.id {
        return None;
    }
    let base = after.text.as_deref()?;
    let ours = before.text.as_deref()?;
    let theirs = current.text.as_deref()?;
    if base.len() + ours.len() + theirs.len() > 384 * 1024 {
        return None;
    }
    let merged = diffy::merge(base, theirs, ours).ok()?;
    Some(Snapshot { id: current.id.clone(), text: Some(merged) })
}

#[cfg(test)]
mod persistence_tests;

#[cfg(test)]
mod tests {
    use super::*;
    fn file(text: &str) -> Snapshot {
        Snapshot {
            id: Some(FileIdentity { volume_serial_number: "1".into(), file_id: "A".into() }),
            text: Some(text.into()),
        }
    }
    #[test]
    fn unrelated_edits_survive_but_overlap_or_identity_changes_stop_restore() {
        let before = file("before\nb\nc\nd\n");
        let after = file("agent\nb\nc\nd\n");
        let user = file("agent\nb\nc\nuser\n");
        assert_eq!(
            reverse(&before, &after, &user).and_then(|s| s.text).as_deref(),
            Some("before\nb\nc\nuser\n")
        );
        assert!(reverse(&before, &after, &file("user\nb\nc\nd\n")).is_none());
        let mut replaced = user;
        replaced.id = None;
        assert!(reverse(&before, &after, &replaced).is_none());
    }
}
