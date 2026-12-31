use super::*;

impl Inventory {
    pub(super) fn at(
        self,
        labels: WorkspaceSessionProjection,
        activity: &[CheckpointActivity],
        simulate: Option<CheckpointPolicy>,
        now: u64,
    ) -> Result<Plan> {
        let policy = simulate.unwrap_or(self.policy);
        policy::validate(&policy)?;
        let scope: BTreeMap<_, _> =
            labels.sessions.iter().map(|s| (s.session_id, s.workspace_id)).collect();
        let mut known = BTreeMap::new();
        for a in activity {
            ensure!(known.insert((a.session, a.turn), a).is_none(), "checkpoint.duplicate_status");
        }
        let mut points = BTreeMap::<Task, Point>::new();
        let mut owners = BTreeMap::new();
        for (&attempt, info) in &self.receipt_data {
            let Some(a) = known.get(&attempt) else { continue };
            if scope.get(&a.session) != Some(&a.workspace)
                || info.workspace.is_some_and(|id| id != a.workspace)
            {
                continue;
            }
            let key = (a.session, a.root);
            owners.insert(attempt, key);
            let pinned = self.pins.contains(&key);
            let point = points.entry(key).or_insert_with(|| Point {
                turn: a.turn,
                workspace: a.workspace,
                latest: info.latest,
                receipts: vec![],
                legacy: vec![],
                bytes: 0,
                status: if pinned { CheckpointStatus::Pinned } else { CheckpointStatus::Retained },
                pinned,
            });
            ensure!(point.workspace == a.workspace, "checkpoint.scope_changed");
            if info.latest > point.latest {
                point.turn = a.turn;
                point.latest = info.latest;
            }
            if !a.completed || info.unsettled || !self.legacy_settled(a, &info.legacy) {
                point.status = CheckpointStatus::Protected;
            }
            point.receipts.extend_from_slice(&info.receipts);
            point.legacy.extend_from_slice(&info.legacy);
            point.bytes += info.bytes;
        }
        let mut order: Vec<_> = points.keys().copied().collect();
        order.sort_by_key(|k| (points[k].latest, *k));
        let mut counts = BTreeMap::<SessionId, u32>::new();
        let mut excess = BTreeSet::new();
        let lifetime = u64::from(policy.retention_days) * 86400;
        for &key in order.iter().rev() {
            let row = points.get_mut(&key).expect("ordered point");
            if row.status != CheckpointStatus::Retained {
                continue;
            }
            if now.saturating_sub(row.latest.0) > lifetime {
                row.status = CheckpointStatus::Expired;
            } else {
                let count = counts.entry(key.0).or_default();
                *count += 1;
                if *count > policy.recent_tasks {
                    excess.insert(key);
                }
            }
        }

        // Charge a shared body once, to its last surviving owner. A reference
        // that cannot be attributed is a reason to keep a body, never to delete it.
        for (bytes, links) in &self.shared {
            let mut outsider = false;
            let best = links
                .iter()
                .filter_map(|link| match owners.get(link) {
                    Some(k) => Some(*k),
                    None => {
                        outsider = true;
                        None
                    }
                })
                .max_by_key(|k| {
                    let p = &points[k];
                    let priority = if p.status == CheckpointStatus::Expired {
                        0
                    } else if excess.contains(k) {
                        1
                    } else {
                        2
                    };
                    (priority, p.latest, *k)
                });
            if let Some(key) = best
                && !outsider
            {
                points.get_mut(&key).expect("body owner").bytes += *bytes;
            }
        }
        let mut remaining = self.bytes;
        for point in points.values().filter(|r| r.status == CheckpointStatus::Expired) {
            remaining = remaining.saturating_sub(point.bytes);
        }
        let soft = u64::from(policy.soft_limit_mib) * policy::MIB;
        for key in order {
            if remaining < soft {
                break;
            }
            if excess.contains(&key) {
                let row = points.get_mut(&key).expect("old point");
                row.status = CheckpointStatus::Pressure;
                remaining = remaining.saturating_sub(row.bytes);
            }
        }
        // The choice to clear is bound to the same policy, protected attempts
        // and visible candidates. A day boundary or a pin can invalidate a dialog.
        let mut digest = blake3::Hasher::new();
        digest.update(&serde_json::to_vec(&(self.generation, policy, self.bytes, self.charge))?);
        for (k, p) in &points {
            digest.update(&serde_json::to_vec(&(
                k,
                p.turn,
                p.workspace,
                p.latest,
                p.status,
                p.pinned,
                p.bytes,
                p.receipts.len(),
                p.legacy.len(),
            ))?);
        }
        let revision = digest.finalize().to_hex().to_string();
        Ok(Plan { inventory: self, points, labels, policy, revision })
    }

    fn legacy_settled(&self, a: &CheckpointActivity, entries: &[usize]) -> bool {
        if entries.is_empty() {
            return true;
        }
        let _guard = vault::guard(&self.root);
        let Ok(_held) = vault::folder(&self.root, false) else {
            return false;
        };
        let ledger = Ledger {
            session: a.session,
            workspace: a.workspace,
            root: self.root.clone(),
            expected: Default::default(),
        };
        entries.iter().all(|&i| {
            let entry = &self.legacy[i];
            ledger.legacy_read(&entry.path).is_ok_and(|r| r.settled())
        })
    }
}
