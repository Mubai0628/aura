use crate::{
    MemoryDocument, MemoryMetadata, MemoryScope, MemoryService, MemoryWrite, Vault, VaultRoots,
    WriteActor, canvas::SourceState,
};
use aura_config::{AuraPaths, SettingsFacade};
use aura_domain_common::{SessionId, WorkspacePath};
use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

struct PublicationLimits {
    total: usize,
    rebuild_max_ms: u64,
    edit_p95_ms: u64,
    create_p95_ms: u64,
    archive_p95_ms: u64,
    restore_p95_ms: u64,
}

const LIMITS: [PublicationLimits; 2] = [
    PublicationLimits {
        total: 1_000,
        rebuild_max_ms: 4_292,
        edit_p95_ms: 195,
        create_p95_ms: 169,
        archive_p95_ms: 29,
        restore_p95_ms: 44,
    },
    PublicationLimits {
        total: 10_000,
        rebuild_max_ms: 35_918,
        edit_p95_ms: 911,
        create_p95_ms: 878,
        archive_p95_ms: 520,
        restore_p95_ms: 567,
    },
];

#[test]
fn measure_native_association_publication() {
    let exceeded: Vec<_> = LIMITS.iter().flat_map(measure).collect();
    assert!(exceeded.is_empty(), "{}", exceeded.join("\n"));
}

#[test]
fn edit_p95_gate_accepts_the_limit_and_excludes_only_the_slowest_sample() {
    let limits = &LIMITS[0];
    let check = |samples| metrics(limits.total, "edit", samples, 95, limits.edit_p95_ms);
    let mut durations = vec![Duration::from_millis(limits.edit_p95_ms); 20];
    durations[0] += Duration::from_nanos(1);
    assert!(check(durations.clone()).is_none());
    durations[1] += Duration::from_nanos(1);
    assert!(check(durations).is_some());
}

fn measure(limits: &PublicationLimits) -> Vec<String> {
    let total = limits.total;
    let mut trace = HostTrace::new(total);
    let root = tempfile::tempdir().expect("isolated benchmark Vault");
    let data = root.path();
    let roots = VaultRoots::new(data.join("notes"), data.join("memory-vaults"));
    let settings = Arc::new(
        SettingsFacade::open(AuraPaths::from_roots(data.join("config"), data.join("data")))
            .expect("isolated settings"),
    );
    fs::create_dir_all(&roots.global).expect("benchmark notes");
    let session = SessionId::new();
    let archived = Arc::new(AtomicBool::new(false));
    for i in 0..total {
        let mut metadata = MemoryMetadata::new(MemoryScope::Global, "experience".into());
        if i < 1_000 {
            metadata.source_sessions.push(session);
        }
        let body = format!("# Synthetic note {i}\nInvestigate src/groups/group-{}.rs.", i / 2);
        let text = crate::render(&MemoryDocument { metadata, body }).expect("fixture Markdown");
        fs::write(roots.global.join(format!("note-{i}.md")), text).expect("benchmark note");
    }
    let open = || {
        let memory = MemoryService::new(roots.clone());
        let flag = archived.clone();
        memory.configure_native_association(&settings, move || {
            Some(BTreeMap::from([(
                session.to_string(),
                if flag.load(Ordering::Acquire) {
                    SourceState::Archived
                } else {
                    SourceState::Active
                },
            )]))
        });
        memory
    };
    let mut full = Vec::new();
    for sample in 1..=5 {
        let memory = open();
        let vault = memory.global_vault().expect("benchmark Vault");
        let cache = vault.cache.with_extension("canvas-v2.json");
        assert!(cache.starts_with(data));
        if cache.exists() {
            fs::remove_file(&cache).expect("discard disposable graph");
        }
        let start = Instant::now();
        vault.rebuild().expect("rebuild index and association");
        let indexed = start.elapsed();
        memory.canvas_view(None, &[]).expect("open fresh projection");
        assert_eq!(settle(&memory).nodes.len(), total);
        let published = start.elapsed();
        full.push(published);
        trace.record("full", sample, published);
        println!(
            "native corpus={total} full_sample={sample} index_ms={:.2} projection_ms={:.2}",
            indexed.as_secs_f64() * 1_000.0,
            (published - indexed).as_secs_f64() * 1_000.0
        );
    }
    let count = if total == 10_000 { total - 50 } else { total };
    for i in count..total {
        fs::remove_file(roots.global.join(format!("note-{i}.md")))
            .expect("make room for write metadata");
    }
    let memory = open();
    let vault = memory.global_vault().expect("reopen benchmark Vault");
    vault.rebuild().expect("index reduced corpus");
    memory.canvas_view(None, &[]).expect("open benchmark projection");
    let mut edits = Vec::new();
    let mut archive = Vec::new();
    let mut restore = Vec::new();
    let mut revision = settle(&memory).revision;
    for i in 0..20 {
        let start = Instant::now();
        edit(&vault, i);
        let view = settle(&memory);
        assert!(view.revision > revision);
        let elapsed = start.elapsed();
        edits.push(elapsed);
        trace.record("edit", i + 1, elapsed);
        revision = view.revision;
        for (is_archived, samples) in [(true, &mut archive), (false, &mut restore)] {
            let start = Instant::now();
            archived.store(is_archived, Ordering::Release);
            memory.native_archive_changed();
            let view = settle(&memory);
            let affected = view
                .nodes
                .values()
                .filter(|node| node.weight.as_ref().is_some_and(|w| w.archived_sources != 0))
                .count();
            assert_eq!(affected, if is_archived { 1_000 } else { 0 });
            let elapsed = start.elapsed();
            samples.push(elapsed);
            trace.record(if is_archived { "archive" } else { "restore" }, i + 1, elapsed);
        }
    }
    // A new note changes the document count; it must not rescore the whole Vault.
    let mut creates = Vec::new();
    for i in 0..20 {
        let start = Instant::now();
        create(&vault, count + i);
        let view = settle(&memory);
        assert!(view.revision > revision);
        let elapsed = start.elapsed();
        creates.push(elapsed);
        trace.record("create", i + 1, elapsed);
        revision = view.revision;
    }
    let exceeded = [
        ("full", full, 100, limits.rebuild_max_ms),
        ("edit", edits, 95, limits.edit_p95_ms),
        ("create", creates, 95, limits.create_p95_ms),
        ("archive_1000", archive, 95, limits.archive_p95_ms),
        ("restore_1000", restore, 95, limits.restore_p95_ms),
    ]
    .into_iter()
    .filter_map(|(name, samples, rank, limit)| metrics(total, name, samples, rank, limit))
    .collect();
    let counters = aura_windows_platform::current_process_working_set().expect("working set");
    println!(
        "native corpus={total} published={count} rss={} peak_rss={} derived={} controls={}",
        counters.working_set_bytes,
        counters.peak_working_set_bytes,
        vault.cache.with_extension("canvas-v2.json").metadata().expect("derived cache").len(),
        size(&roots.cache.with_file_name("memory-association-control")),
    );
    exceeded
}

struct HostTrace {
    total: usize,
    start: Instant,
    cpu: Option<aura_windows_platform::CpuLoad>,
}

impl HostTrace {
    fn new(total: usize) -> Self {
        Self { total, start: Instant::now(), cpu: aura_windows_platform::CpuLoad::start().ok() }
    }

    fn record(&mut self, action: &str, sample: usize, cost: Duration) {
        let busy = self.cpu.as_mut().and_then(|cpu| cpu.busy_percent().ok());
        let free = aura_windows_platform::physical_memory().ok().map(|memory| memory.available);
        let rss = aura_windows_platform::current_process_working_set()
            .ok()
            .map(|memory| memory.working_set_bytes);
        println!(
            "native_load corpus={} action={action} sample={sample} elapsed_ms={:.2} cost_ms={:.2} cpu_percent={busy:?} free_bytes={free:?} rss={rss:?}",
            self.total,
            self.start.elapsed().as_secs_f64() * 1000.0,
            cost.as_secs_f64() * 1000.0
        );
    }
}

fn metrics(
    total: usize,
    name: &str,
    mut durations: Vec<Duration>,
    gate_percentile: usize,
    limit_ms: u64,
) -> Option<String> {
    durations.sort_unstable();
    let percentile = |p: usize| durations[(durations.len() * p).div_ceil(100) - 1];
    let ms = |d: Duration| d.as_secs_f64() * 1_000.0;
    println!(
        "native corpus={total} probe={name} runs={} p50_ms={:.2} p95_ms={:.2} max_ms={:.2} gate_p{gate_percentile}_ms={limit_ms}",
        durations.len(),
        ms(percentile(50)),
        ms(percentile(95)),
        ms(percentile(100)),
    );
    let measured = percentile(gate_percentile);
    (measured > Duration::from_millis(limit_ms)).then(|| {
        format!("native corpus={total} probe={name} p{gate_percentile} {measured:?} exceeded {limit_ms} ms")
    })
}

fn settle(memory: &MemoryService) -> crate::canvas::CanvasView {
    for _ in 0..50_000 {
        if !memory.advance_canvas().expect("advance benchmark projection") {
            let view = memory.canvas_view(None, &[]).expect("publish graph");
            if !view.pending {
                return view;
            }
        }
    }
    panic!("benchmark graph never settled");
}

fn edit(vault: &Vault, i: usize) {
    let path = WorkspacePath::parse(format!("note-{i}.md")).expect("fixture path");
    let mut record = vault.read_path(&path).expect("current revision");
    record.note.body.push_str(&format!("\nExercise src/groups/update-{i}.rs."));
    vault
        .write(
            &[MemoryWrite { path, note: record.note, expected_hash: Some(record.hash) }],
            &WriteActor::default(),
        )
        .expect("publish fixture write");
}

fn create(vault: &Vault, i: usize) {
    let metadata = MemoryMetadata::new(MemoryScope::Global, "experience".into());
    let body = format!(
        "# Synthetic note {i}
Investigate src/groups/new-{i}.rs."
    );
    let path = WorkspacePath::parse(format!("note-{i}.md")).expect("fixture path");
    vault
        .write(
            &[MemoryWrite { path, note: MemoryDocument { metadata, body }, expected_hash: None }],
            &WriteActor::default(),
        )
        .expect("publish fixture create");
}

fn size(root: &Path) -> u64 {
    fs::read_dir(root)
        .expect("control folder")
        .map(|result| result.expect("control file").metadata().expect("control metadata").len())
        .sum()
}
