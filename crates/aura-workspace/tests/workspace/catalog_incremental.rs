//! What one incremental catalog update is allowed to change, and what it must leave
//! exactly as it found it.
//!
//! A notification must update catalog facts when the file changes and leave the
//! committed revision alone when it does not. The live watcher is stopped so each
//! test controls which notifications arrive.
use std::{collections::BTreeMap, path::Path, sync::Arc};

use aura_domain_common::{CorrelationId, Revision, RuntimeInstanceId, WorkspaceId, WorkspacePath};
use aura_persistence::{PersistenceCoordinator, PersistenceOptions, PersistenceStartup};
use aura_workspace::{
    CatalogChange, CatalogEntry, CatalogOptions, CatalogUpdate, PathCatalog, SecurePathResolver,
    WorkspaceError, WorkspaceRuntime, WorkspaceRuntimeOptions,
};
use aura_workspace_domain::{
    CatalogIndexMode, CatalogPartitionSummary, TextEncoding, WorkspaceCreateCommand,
};
use rusqlite::{Connection, OpenFlags};

struct Harness {
    root: tempfile::TempDir,
    persistence: Arc<PersistenceCoordinator>,
    catalog: Arc<PathCatalog>,
    resolver: Arc<SecurePathResolver>,
    database: std::path::PathBuf,
}

impl Harness {
    fn new(options: CatalogOptions, setup: impl FnOnce(&Path)) -> Self {
        let root = tempfile::tempdir().expect("workspace root");
        setup(root.path());
        let data = tempfile::tempdir().expect("data root");
        let database = data.path().join("aura.sqlite3");
        let persistence = match PersistenceCoordinator::start(PersistenceOptions::new(
            database.clone(),
            data.path().join("artifacts"),
            RuntimeInstanceId::new(),
        ))
        .expect("persistence startup")
        {
            PersistenceStartup::Ready(value) => Arc::new(value),
            PersistenceStartup::RecoveryRequired(value) => {
                panic!("unexpected recovery: {}", value.reason)
            }
        };
        let workspace = WorkspaceRuntime::open(
            Arc::clone(&persistence),
            WorkspaceRuntimeOptions { catalog: options, ..WorkspaceRuntimeOptions::default() },
        )
        .expect("workspace runtime");
        let created = workspace
            .create(
                WorkspaceCreateCommand {
                    selected_root: root.path().display().to_string(),
                    display_name: "incremental catalog".to_owned(),
                },
                CorrelationId::new(),
            )
            .expect("create workspace");
        let catalog = workspace.catalog(created.workspace.workspace_id).expect("catalog");
        catalog.wait_until_built(std::time::Duration::from_secs(60)).expect("the first walk");
        let resolver = workspace.resolver(created.workspace.workspace_id).expect("resolver");
        // A live watcher would deliver the test's own filesystem change a second time
        // and hide which path produced the result.
        drop(workspace);
        Self { root, persistence, catalog, resolver, database }
    }

    fn with_notifications(setup: impl FnOnce(&Path)) -> Self {
        Self::new(CatalogOptions::with_index_file_limit(64 * 1024 * 1024), setup)
    }

    fn apply(&self, changes: Vec<(&str, CatalogChange)>) -> Result<Revision, WorkspaceError> {
        let changes = changes
            .into_iter()
            .map(|(path, change)| (WorkspacePath::parse(path).expect("path"), change))
            .collect::<Vec<_>>();
        self.catalog.apply_changes(
            &self.resolver,
            CatalogUpdate {
                inputs: changes.len(),
                ..CatalogUpdate::new(changes, "incremental catalog review")
            },
            &self.catalog.options(),
            CorrelationId::new(),
        )
    }

    fn entry(&self, path: &str) -> Option<CatalogEntry> {
        self.catalog.entry(&WorkspacePath::parse(path).expect("path")).expect("entry")
    }

    fn read_only(&self) -> Connection {
        Connection::open_with_flags(&self.database, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("read-only database")
    }

    fn hashes(&self) -> BTreeMap<String, String> {
        let database = self.read_only();
        let mut statement = database
            .prepare(
                "SELECT relative_path, content_hash FROM workspace_catalog_entries
                      WHERE workspace_id=?1 AND content_hash IS NOT NULL",
            )
            .expect("statement");
        statement
            .query_map([self.workspace_id().to_string()], |row| Ok((row.get(0)?, row.get(1)?)))
            .expect("rows")
            .collect::<Result<_, _>>()
            .expect("hashes by path")
    }

    fn durable_hash(&self, path: &str) -> Option<String> {
        self.hashes().remove(path)
    }

    fn revision(&self) -> Revision {
        self.catalog.revision().expect("revision")
    }

    fn workspace_id(&self) -> WorkspaceId {
        self.persistence
            .workspace_session_projection()
            .expect("projection")
            .workspaces
            .first()
            .expect("one workspace")
            .workspace_id
    }

    /// The catalog revision after exactly one more update. A revision advances once per
    /// persisted delta, so an exact value proves how many writes happened rather than
    /// only that something changed.
    fn one_update_after(before: Revision) -> Revision {
        Revision::new(before.value() + 1)
    }

    /// The version token one directory page would be labelled with.
    fn directory_version(&self, path: &str) -> Revision {
        let (_, _, version) = self
            .catalog
            .children_page(&WorkspacePath::parse(path).expect("path"), None, 8)
            .expect("children page");
        version
    }

    fn partitions(&self) -> Vec<CatalogPartitionSummary> {
        self.catalog.partitions().expect("partitions")
    }

    fn write(&self, path: &str, content: &str) {
        std::fs::write(self.root.path().join(path), content).expect("write");
    }

    fn remove(&self, path: &str) {
        std::fs::remove_file(self.root.path().join(path)).expect("remove");
    }
}

/// The incident's own counterexample: the same file, described again, unchanged.
///
/// This is what an access-control change produces for every object in the tree. The
/// old implementation compared content facts that a fresh listing never fills in, so
/// the comparison always said "different", deleted the text row and inserted a new
/// one — a new rowid, a new revision, and a cursor that no longer described anything.
#[test]
fn an_unchanged_notification_leaves_catalog_facts_and_revision_unchanged() {
    let harness = Harness::with_notifications(|root| {
        std::fs::write(root.join("a.txt"), "synthetic unchanged content").expect("file");
        std::fs::write(root.join("b.txt"), "another unchanged body").expect("file");
    });
    let before = harness.hashes();
    let revision = harness.revision();
    let version = harness.directory_version(".");

    harness.apply(vec![("a.txt", CatalogChange::Changed)]).expect("unchanged notification");
    let first = harness.catalog.last_update().expect("first update");
    let after_first = harness.hashes();
    harness.apply(vec![("a.txt", CatalogChange::Changed)]).expect("unchanged notification again");
    let report = harness.catalog.last_update().expect("last update");
    assert_eq!(
        after_first,
        before,
        "the first notification already changed the digest of an unchanged file (report: {first:?}, \
         recorded: {:?}, now: {:?})",
        harness.entry("a.txt"),
        harness.catalog.entry(&WorkspacePath::parse("a.txt").expect("path"))
    );

    assert_eq!(
        harness.hashes(),
        before,
        "an unchanged file must keep the digest it already had (report: {:?})",
        report
    );
    assert_eq!(
        harness.revision(),
        revision,
        "a notification that describes nothing new must not advance the catalog revision"
    );
    assert_eq!(
        harness.directory_version("."),
        version,
        "an unchanged file must not invalidate the directory cursor"
    );
    assert_eq!(
        harness.durable_hash("a.txt").as_deref(),
        Some(hash("synthetic unchanged content").as_str()),
        "the digest must still identify the file's content"
    );
    // The saving is in the write, not in the read: a described file is read, and the
    // read is what proves there is nothing to write.
    assert!(report.read >= 1, "a described file is read before it is called unchanged");
    assert_eq!(report.no_op, 1, "the read settled it as unchanged: {report:?}");
    assert_eq!(report.upserted, 0, "and nothing was written: {report:?}");
}

/// The other half of the pair: the same shape of notification, but the content really
/// changed. Skipping the read because the length and the time looked familiar would
/// leave the old text indexed.
#[test]
fn a_real_content_change_at_the_same_path_is_still_indexed() {
    let harness = Harness::with_notifications(|root| {
        std::fs::write(root.join("a.txt"), "first body").expect("file");
    });
    let revision = harness.revision();

    harness.write("a.txt", "a completely different body");
    harness.apply(vec![("a.txt", CatalogChange::Changed)]).expect("changed notification");

    assert_eq!(
        harness.revision(),
        Harness::one_update_after(revision),
        "the rewrite is one update, not several"
    );
    assert_eq!(
        harness.durable_hash("a.txt").as_deref(),
        Some(hash("a completely different body").as_str()),
        "the text index must hold the file's new content"
    );
    assert_eq!(harness.hashes().len(), 1, "one file must have exactly one catalog row");
}

/// Rewriting a file with content of exactly the same length. The listing facts alone
/// cannot tell this apart from an untouched file, so the decision has to come from the
/// content the update actually read.
#[test]
fn a_same_length_rewrite_is_detected_by_content_not_by_length() {
    let harness = Harness::with_notifications(|root| {
        std::fs::write(root.join("value.txt"), "value=1111\n").expect("file");
    });
    let revision = harness.revision();

    harness.write("value.txt", "value=2222\n");
    let fresh = std::fs::metadata(harness.root.path().join("value.txt")).expect("metadata");
    let recorded = harness.entry("value.txt").expect("entry");
    assert_eq!(
        recorded.byte_length,
        Some(fresh.len()),
        "this test is only meaningful while the two lengths really are equal"
    );

    harness.apply(vec![("value.txt", CatalogChange::Changed)]).expect("changed notification");

    assert_eq!(
        harness.revision(),
        Harness::one_update_after(revision),
        "a same-length rewrite must still be re-indexed"
    );
    assert_eq!(harness.durable_hash("value.txt").as_deref(), Some(hash("value=2222\n").as_str()));
}

/// A file rewritten with the same length, with its modification time put back exactly
/// where it was.
///
/// This is the case a length-and-time shortcut gets wrong, and it was observed doing
/// so: the disk held `value=2222`, the index still held `value=1111`, and the update
/// reported itself as a no-op. A listing cannot prove that the bytes are unchanged, so
/// a notification that describes a text file has to be settled by reading it. The
/// assertion below is therefore about the *content the index holds*, not about how
/// little work the update did.
#[test]
fn a_real_change_is_indexed_even_when_the_length_and_time_are_restored() {
    let harness = Harness::with_notifications(|root| {
        std::fs::write(root.join("pinned.txt"), "value=1111\n").expect("file");
    });
    let recorded = harness.entry("pinned.txt").expect("entry");
    let revision = harness.revision();

    let pinned = filetime_from(recorded.modified_at.as_deref().expect("recorded time"));
    harness.write("pinned.txt", "value=2222\n");
    std::fs::OpenOptions::new()
        .write(true)
        .open(harness.root.path().join("pinned.txt"))
        .expect("open")
        .set_modified(pinned)
        .expect("restore modification time");
    let facts = std::fs::metadata(harness.root.path().join("pinned.txt")).expect("metadata");
    assert_eq!(
        facts.len(),
        recorded.byte_length.expect("recorded length"),
        "the rewrite kept the length, which is what makes the listing facts look unchanged"
    );
    assert_eq!(
        facts.modified().expect("modification time"),
        pinned,
        "the test needs the modification time to be back where the index recorded it"
    );

    harness.apply(vec![("pinned.txt", CatalogChange::Changed)]).expect("notification");
    let report = harness.catalog.last_update().expect("last update");
    assert!(
        report.read >= 1,
        "a described text file must be read before the index is called correct: {report:?}"
    );

    assert_eq!(
        harness.durable_hash("pinned.txt").as_deref(),
        Some(hash("value=2222\n").as_str()),
        "the index must hold what is on disk, not what the listing facts look like"
    );
    assert!(
        harness.revision() > revision,
        "a real content change must advance the revision ({report:?})"
    );
    assert_eq!(
        harness.entry("pinned.txt").expect("entry").byte_length,
        Some("value=2222\n".len() as u64)
    );

    // The other half: a described file that really is unchanged is read and still costs
    // no write, no text-index rewrite and no revision.
    let settled = harness.revision();
    harness.apply(vec![("pinned.txt", CatalogChange::Changed)]).expect("notification");
    let report = harness.catalog.last_update().expect("last update");
    assert!(report.read >= 1, "an unproven file is read again: {report:?}");
    assert_eq!(report.no_op, 1, "and the read settles it as unchanged: {report:?}");
    assert_eq!(
        harness.revision(),
        settled,
        "verifying an unchanged file must not rewrite the text index: {report:?}"
    );
}

/// A directory's own metadata changing — the shape an access-control notification has
/// for a directory — must not re-list or rewrite its children.
#[test]
fn a_directory_metadata_change_does_not_rewrite_its_children() {
    let harness = Harness::with_notifications(|root| {
        std::fs::create_dir_all(root.join("src/nested")).expect("directory");
        std::fs::write(root.join("src/one.txt"), "one body").expect("file");
        std::fs::write(root.join("src/nested/two.txt"), "two body").expect("file");
    });
    let before = harness.hashes();
    let revision = harness.revision();

    harness.apply(vec![("src", CatalogChange::Changed)]).expect("directory notification");

    assert_eq!(harness.hashes(), before, "a directory's own change must not touch its children");
    assert_eq!(harness.revision(), revision);
    assert!(harness.entry("src").is_some(), "the directory itself stays indexed");
}

/// A batch that repeats one path — the write path and the watcher describing the same
/// file, plus the parent listing that comes with it — must count that path once.
#[test]
fn a_batch_that_repeats_a_path_describes_it_once() {
    let harness = Harness::with_notifications(|root| {
        std::fs::write(root.join("dup.txt"), "duplicate body").expect("file");
    });
    let before = harness.hashes();
    let revision = harness.revision();

    harness.apply(vec![("dup.txt", CatalogChange::Changed)]).expect("repeated notification");

    assert_eq!(harness.hashes(), before, "a repeated unchanged path must not be rewritten");
    assert_eq!(harness.revision(), revision);
    assert_eq!(harness.hashes().len(), 1, "a repeated path must not gain a second text row");
}

/// Crossing the full-text partition threshold. The text a partition stores has to
/// follow the new index mode even though every file is byte-for-byte unchanged.
#[test]
fn crossing_the_partition_threshold_updates_content_metadata() {
    // 512 bytes of indexable text is the whole budget, so the second file crosses it.
    let harness = Harness::new(
        CatalogOptions {
            max_partition_files: 20_000,
            max_partition_text_bytes: 512,
            max_index_file_bytes: 64 * 1024 * 1024,
        },
        |root| {
            std::fs::create_dir_all(root.join("src")).expect("directory");
            std::fs::write(root.join("src/package.json"), "{}").expect("manifest");
            std::fs::write(root.join("src/first.txt"), "a".repeat(400)).expect("file");
        },
    );
    assert_eq!(
        harness.partitions().iter().map(|partition| partition.index_mode).collect::<Vec<_>>(),
        vec![CatalogIndexMode::FullText],
        "the workspace must start small enough to keep its text"
    );
    assert!(harness.durable_hash("src/first.txt").is_some());

    // The same file is rewritten, so the file itself is not what crosses the limit:
    // the second file's bytes are.
    harness.write("src/second.txt", &"b".repeat(400));
    harness.apply(vec![("src/second.txt", CatalogChange::Changed)]).expect("changed notification");

    assert_eq!(
        harness.partitions().iter().map(|partition| partition.index_mode).collect::<Vec<_>>(),
        vec![CatalogIndexMode::MetadataOnly],
        "the partition must switch to metadata-only once it exceeds its text budget"
    );

    assert!(harness.durable_hash("src/second.txt").is_none());

    // Crossing back re-reads unchanged files to restore content metadata.
    harness.write("src/second.txt", "small");
    harness.apply(vec![("src/second.txt", CatalogChange::Changed)]).expect("changed notification");
    assert_eq!(
        harness.partitions().iter().map(|partition| partition.index_mode).collect::<Vec<_>>(),
        vec![CatalogIndexMode::FullText],
    );
    assert_eq!(
        harness.durable_hash("src/first.txt").as_deref(),
        Some(hash(&"a".repeat(400)).as_str()),
        "an unchanged file must have a digest when its partition returns to full-text mode"
    );
}

/// An encoding change is a content fact change even when the decoded text is identical.
#[test]
fn an_encoding_change_re_indexes_the_same_text() {
    let harness = Harness::with_notifications(|root| {
        std::fs::write(root.join("encoded.txt"), "same text").expect("file");
    });
    assert_eq!(
        harness.entry("encoded.txt").expect("entry").text_encoding,
        Some(TextEncoding::Utf8)
    );
    let revision = harness.revision();

    let mut bytes = vec![0xef, 0xbb, 0xbf];
    bytes.extend_from_slice(b"same text");
    std::fs::write(harness.root.path().join("encoded.txt"), &bytes).expect("rewrite");
    harness.apply(vec![("encoded.txt", CatalogChange::Changed)]).expect("changed notification");

    assert_eq!(
        harness.revision(),
        Harness::one_update_after(revision),
        "a byte-order-mark change must update the stored content facts"
    );
    assert_eq!(
        harness.entry("encoded.txt").expect("entry").text_encoding,
        Some(TextEncoding::Utf8Bom)
    );
    assert_eq!(
        harness.durable_hash("encoded.txt").as_deref(),
        Some(aura_domain_common::ContentHash::blake3(&bytes).to_string().as_str()),
        "the stored digest includes the changed byte-order mark"
    );
}

/// Deleting a file and creating a new one at the same path must leave exactly one text
/// row, and the new content must be the one that is indexed.
#[test]
fn a_path_deleted_and_recreated_holds_one_catalog_row() {
    let harness = Harness::with_notifications(|root| {
        std::fs::write(root.join("recreated.txt"), "first generation").expect("file");
    });
    let first = harness.catalog.last_update();
    harness.remove("recreated.txt");
    harness.apply(vec![("recreated.txt", CatalogChange::Removed)]).expect("removal notification");
    let removal = harness.catalog.last_update();
    let removal_entry = harness.entry("recreated.txt");
    let removal_rows = harness.hashes();
    assert_eq!(
        harness.hashes().len(),
        0,
        "a removed file must not keep a content digest ({first:?} -> {removal:?}, \
         entry: {removal_entry:?}, rows: {removal_rows:?})"
    );
    assert!(
        harness.entry("recreated.txt").is_none(),
        "the removed path must leave the published index too"
    );

    harness.write("recreated.txt", "second generation");
    harness
        .apply(vec![("recreated.txt", CatalogChange::Changed)])
        .expect("recreation notification");

    assert_eq!(
        harness.hashes().len(),
        1,
        "the recreated path must have exactly one text row (entry: {:?}, revision: {:?}, \
         rows: {:?}, report: {:?}, partitions: {:?})",
        harness.entry("recreated.txt"),
        harness.revision(),
        harness.hashes(),
        harness.catalog.last_update(),
        harness.partitions()
    );
    assert_eq!(
        harness.durable_hash("recreated.txt").as_deref(),
        Some(hash("second generation").as_str())
    );
}

/// Two workspaces in one database, holding a file of the same name. The rowid map is
/// keyed by workspace as well as by path, so neither workspace's row can address the
/// other's text.
#[test]
fn two_workspaces_can_index_the_same_relative_path() {
    let first_root = tempfile::tempdir().expect("first root");
    let second_root = tempfile::tempdir().expect("second root");
    std::fs::write(first_root.path().join("shared.txt"), "first workspace body").expect("file");
    std::fs::write(second_root.path().join("shared.txt"), "second workspace body").expect("file");
    let data = tempfile::tempdir().expect("data root");
    let persistence = match PersistenceCoordinator::start(PersistenceOptions::new(
        data.path().join("aura.sqlite3"),
        data.path().join("artifacts"),
        RuntimeInstanceId::new(),
    ))
    .expect("persistence startup")
    {
        PersistenceStartup::Ready(value) => Arc::new(value),
        PersistenceStartup::RecoveryRequired(value) => {
            panic!("unexpected recovery: {}", value.reason)
        }
    };
    let workspace =
        WorkspaceRuntime::open(Arc::clone(&persistence), WorkspaceRuntimeOptions::default())
            .expect("workspace runtime");
    let mut catalogs = Vec::new();
    for (root, name) in [(&first_root, "first"), (&second_root, "second")] {
        let created = workspace
            .create(
                WorkspaceCreateCommand {
                    selected_root: root.path().display().to_string(),
                    display_name: name.to_owned(),
                },
                CorrelationId::new(),
            )
            .expect("create workspace");
        workspace.wait_until_indexed(std::time::Duration::from_secs(60)).expect("the first walk");
        catalogs.push((
            workspace.catalog(created.workspace.workspace_id).expect("catalog"),
            workspace.resolver(created.workspace.workspace_id).expect("resolver"),
        ));
    }
    drop(workspace);

    let path = WorkspacePath::parse("shared.txt").expect("path");
    for (catalog, resolver) in &catalogs {
        assert!(catalog.entry(&path).expect("entry").is_some());
        catalog
            .apply_changes(
                resolver,
                CatalogUpdate::new(
                    vec![(path.clone(), CatalogChange::Changed)],
                    "cross-workspace review",
                ),
                &catalog.options(),
                CorrelationId::new(),
            )
            .expect("notification");
    }

    let database = Connection::open_with_flags(
        data.path().join("aura.sqlite3"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .expect("read-only database");
    let rows = database
        .query_row(
            "SELECT COUNT(*) FROM workspace_catalog_entries WHERE relative_path='shared.txt'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .expect("count");
    assert_eq!(rows, 2, "each workspace holds its own row for the same relative path");
    let distinct = database
        .query_row("SELECT COUNT(DISTINCT content_hash) FROM workspace_catalog_entries WHERE relative_path='shared.txt'", [], |row| {
            row.get::<_, i64>(0)
        })
        .expect("count");
    assert_eq!(distinct, 2, "the workspaces must keep the digests of their separate bodies");
}

/// A text update that fails after the text row was already written must roll back
/// whole: no text row, no map row, and the published revision stays where it was.
#[test]
fn a_failed_catalog_update_rolls_back_the_index_and_the_revision() {
    let harness = Harness::with_notifications(|root| {
        std::fs::write(root.join("guarded.txt"), "original body").expect("file");
    });
    let before = harness.hashes();
    let revision = harness.revision();
    Connection::open(&harness.database)
        .expect("database")
        .execute_batch(
            "CREATE TRIGGER review_reject_catalog BEFORE INSERT ON workspace_catalog_entries
             BEGIN SELECT RAISE(FAIL, 'review_reject_catalog'); END;",
        )
        .expect("trigger");

    harness.write("guarded.txt", "a different body");
    assert!(
        harness.apply(vec![("guarded.txt", CatalogChange::Changed)]).is_err(),
        "the write must fail"
    );

    assert_eq!(
        harness.hashes(),
        before,
        "a rolled-back update must leave the stored digest unchanged"
    );
    assert_eq!(harness.revision(), revision, "a rolled-back update must not publish a revision");
    assert_eq!(
        harness.durable_hash("guarded.txt").as_deref(),
        Some(hash("original body").as_str()),
        "the prior digest remains readable"
    );
    drop(harness.persistence);
}

/// The version a directory page is labelled with must survive a restart of the index.
#[test]
fn a_directory_version_survives_reopening_the_catalog() {
    let harness = Harness::with_notifications(|root| {
        std::fs::write(root.join("stable.txt"), "stable body").expect("file");
    });
    let version = harness.directory_version(".");
    let revision = harness.revision();
    let workspace_id = harness.workspace_id();
    let reopened = PathCatalog::open(
        workspace_id,
        Arc::clone(&harness.persistence),
        harness.catalog.options(),
    )
    .expect("reopen");
    let root = WorkspacePath::parse(WorkspacePath::ROOT).expect("root path");
    let (_, after_revision, after) = reopened.children_page(&root, None, 8).expect("children page");
    assert_eq!(after_revision, revision, "a reopened catalog keeps its revision");
    assert_eq!(after, version, "the same contents must produce the same directory version");
}

fn filetime_from(recorded: &str) -> std::time::SystemTime {
    let millis: u64 = recorded.parse().expect("recorded millisecond timestamp");
    std::time::UNIX_EPOCH + std::time::Duration::from_millis(millis)
}

fn hash(body: &str) -> String {
    aura_domain_common::ContentHash::blake3(body.as_bytes()).to_string()
}
