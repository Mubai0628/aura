use super::*;
use rusqlite::{Connection, TransactionBehavior};

impl Inventory {
    /// No empty database on a view or a periodic check of an unused profile.
    pub fn inspect(database: &Path) -> Result<Self> {
        let root = database.with_file_name("task-checkpoints");
        let _lock = vault::guard(&root);
        let mut view = Self {
            root,
            generation: None,
            legacy: vec![],
            policy: CheckpointPolicy::default(),
            bytes: 0,
            charge: 0,
            receipt_data: BTreeMap::new(),
            shared: vec![],
            pins: BTreeSet::new(),
        };
        if !view.root.try_exists()? {
            return Ok(view);
        }
        let _held = vault::folder(&view.root, false)?;
        if vault::ordinary_file(&view.root.join(vault::FILE))? {
            let mut store = Vault::open(&view.root)?;
            let tx = store.db.transaction_with_behavior(TransactionBehavior::Deferred)?;
            view.generation = Some(generation(&tx)?);
            view.policy = policy::get(&tx)?;
            view.bytes = vault::footprint(&tx)?;
            view.charge = view.bytes.saturating_add(vault::reserved(&tx)?);
            let mut q = tx.prepare("SELECT session,turn FROM pins")?;
            for row in q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
                let (session, root) = row?;
                view.pins.insert((session.parse()?, root.parse()?));
            }
            view.receipts(&tx)?;
            view.objects(&tx)?;
        }
        view.legacy = legacy::inventory(&view.root)?;
        for (index, entry) in view.legacy.iter().enumerate() {
            view.bytes = view.bytes.saturating_add(entry.bytes);
            view.charge = view.charge.saturating_add(entry.charge);
            if let Some(turn) = entry.turn {
                let info = view.receipt_data.entry((entry.session, turn)).or_default();
                info.latest = info.latest.max((entry.at, 0));
                info.legacy.push(index);
                info.bytes += entry.bytes;
            }
        }
        Ok(view)
    }

    fn receipts(&mut self, db: &Connection) -> Result<()> {
        let mut q = db.prepare(
            "SELECT session,turn,workspace,id,created,seq,unsettled,length(envelope) FROM receipts",
        )?;
        let mut rows = q.query([])?;
        while let Some(row) = rows.next()? {
            let id = (row.get::<_, String>(0)?.parse()?, row.get::<_, String>(1)?.parse()?);
            let info = self.receipt_data.entry(id).or_default();
            let ws = row.get::<_, String>(2)?.parse()?;
            ensure!(info.workspace.is_none_or(|old| old == ws), "checkpoint.workspace_changed");
            info.workspace = Some(ws);
            info.receipts.push(row.get::<_, String>(3)?);
            info.latest = info.latest.max((u64::try_from(row.get::<_, i64>(4)?)?, row.get(5)?));
            info.unsettled |= row.get::<_, bool>(6)?;
            info.bytes += u64::try_from(row.get::<_, i64>(7)?)?;
        }
        Ok(())
    }

    fn objects(&mut self, db: &Connection) -> Result<()> {
        // Rows are ordered by the ownership index. Most objects have only one
        // owner, so only keep the competing owners for a shared object.
        let mut q = db.prepare(
            "SELECT o.rowid,length(o.envelope),m.session,r.turn FROM members m
            JOIN objects o ON o.session=m.session AND o.key=m.key
            JOIN receipts r ON r.id=m.receipt AND r.session=m.session
            ORDER BY m.session,m.key",
        )?;
        let mut rows = q.query([])?;
        let mut previous = None;
        let mut bytes = 0;
        let mut owners = BTreeSet::new();
        while let Some(row) = rows.next()? {
            let id = row.get::<_, i64>(0)?;
            if previous != Some(id) {
                self.assign(bytes, &mut owners)?;
                previous = Some(id);
                bytes = u64::try_from(row.get::<_, i64>(1)?)?;
            }
            owners.insert((row.get::<_, String>(2)?.parse()?, row.get::<_, String>(3)?.parse()?));
        }
        self.assign(bytes, &mut owners)
    }

    fn assign(&mut self, bytes: u64, owners: &mut BTreeSet<Attempt>) -> Result<()> {
        if owners.len() == 1 {
            let owner = owners.pop_first().expect("one object owner");
            self.receipt_data
                .get_mut(&owner)
                .ok_or_else(|| anyhow::anyhow!("checkpoint.no_owner"))?
                .bytes += bytes;
        } else if !owners.is_empty() {
            self.shared.push((bytes, std::mem::take(owners).into_iter().collect()));
        }
        Ok(())
    }
}

pub(super) fn generation(db: &Connection) -> Result<i64> {
    Ok(db.query_row("SELECT generation FROM controls WHERE id=1", [], |r| r.get(0))?)
}
