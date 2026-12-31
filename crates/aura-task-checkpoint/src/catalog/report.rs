use super::*;
const PAGE: usize = 32;

fn account(usage: &mut CheckpointUsage, point: &Point) {
    usage.tasks += 1;
    usage.bytes += point.bytes;
    usage.pinned += u32::from(point.pinned);
    usage.protected += u32::from(point.status == CheckpointStatus::Protected);
    if point.eligible() {
        usage.reclaimable_bytes += point.bytes;
        usage.reclaimable_tasks += 1;
    }
}

fn clip(s: &str) -> String {
    if s.chars().count() <= 100 {
        return s.to_string();
    }
    s.chars().take(99).chain(std::iter::once('…')).collect()
}

impl Plan {
    pub(super) fn page(&self, query: &CheckpointQuery) -> Result<CheckpointReport> {
        let mut usage = CheckpointUsage::default();
        let mut workspaces = BTreeMap::<WorkspaceId, CheckpointUsage>::new();
        let mut sessions = BTreeMap::<SessionId, CheckpointUsage>::new();
        let mut tasks = vec![];
        let session_names: BTreeMap<_, _> =
            self.labels.sessions.iter().map(|s| (s.session_id, s.title.as_str())).collect();
        let names: BTreeMap<_, _> = self
            .labels
            .workspaces
            .iter()
            .map(|w| (w.workspace_id, w.display_name.as_str()))
            .collect();
        for (&key, p) in &self.points {
            account(&mut usage, p);
            match query.view {
                CheckpointScope::Projects => account(workspaces.entry(p.workspace).or_default(), p),
                CheckpointScope::Sessions { workspace_id } if p.workspace == workspace_id => {
                    account(sessions.entry(key.0).or_default(), p)
                }
                CheckpointScope::Tasks { session_id } if session_id == key.0 => {
                    tasks.push((key, p))
                }
                CheckpointScope::Pinned if p.pinned => tasks.push((key, p)),
                _ => {}
            }
        }
        let name = |id: WorkspaceId| clip(names.get(&id).copied().unwrap_or("工作区"));
        let title = |id: SessionId| {
            clip(
                session_names
                    .get(&id)
                    .copied()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("未命名会话"),
            )
        };
        let total_rows = u32::try_from(workspaces.len() + sessions.len() + tasks.len())?;
        let start = query.offset as usize;
        let items = match query.view {
            CheckpointScope::Projects => {
                let mut rows: Vec<_> = workspaces.into_iter().collect();
                rows.sort_by_key(|(id, s)| (std::cmp::Reverse(s.bytes), *id));
                rows.into_iter()
                    .skip(start)
                    .take(PAGE)
                    .map(|(id, usage)| CheckpointItem::Project {
                        workspace_id: id,
                        project: name(id),
                        usage,
                    })
                    .collect()
            }
            CheckpointScope::Sessions { .. } => {
                let mut rows: Vec<_> = sessions.into_iter().collect();
                rows.sort_by_key(|(id, s)| (std::cmp::Reverse(s.bytes), *id));
                rows.into_iter()
                    .skip(start)
                    .take(PAGE)
                    .map(|(id, usage)| CheckpointItem::Session {
                        session_id: id,
                        title: title(id),
                        usage,
                    })
                    .collect()
            }
            CheckpointScope::Tasks { .. } | CheckpointScope::Pinned => {
                tasks.sort_by_key(|(k, p)| std::cmp::Reverse((p.latest, *k)));
                tasks
                    .into_iter()
                    .skip(start)
                    .take(PAGE)
                    .map(|((session, root), p)| CheckpointItem::Task {
                        session_id: session,
                        root_user_event_id: root,
                        turn_task_id: p.turn,
                        project: name(p.workspace),
                        title: title(session),
                        updated_at_ms: p.latest.0.saturating_mul(1000),
                        records: (p.receipts.len() + p.legacy.len()) as u32,
                        bytes: p.bytes,
                        status: p.status,
                        pinned: p.pinned,
                    })
                    .collect()
            }
        };
        Ok(CheckpointReport {
            revision: self.revision.clone(),
            policy: self.inventory.policy,
            used_bytes: self.inventory.bytes,
            charged_bytes: self.inventory.charge,
            usage,
            items,
            total_rows,
        })
    }
}
