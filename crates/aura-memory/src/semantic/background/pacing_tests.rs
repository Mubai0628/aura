use super::pacing::{Pacer, Pressure};
use super::*;
use crate::{
    MemoryDocument, MemoryMetadata, MemoryScope, MemoryService, MemoryWrite, VaultRoots, WriteActor,
};
use aura_domain_common::WorkspacePath;
use aura_memory_embedding::{EmbeddingInput, fixture::DeterministicSource};
use aura_windows_platform::PhysicalMemory;
use std::sync::atomic::AtomicUsize;

#[test]
fn real_windows_sampling_stays_bounded_when_busy_or_unavailable() {
    let memory = aura_windows_platform::physical_memory().expect("Windows RAM");
    assert!(memory.total >= memory.available && memory.total > 0);
    let mut host = pacing::Host::new();
    let first = host.sample();
    assert!(first >= Pressure::Elevated);
    std::thread::sleep(Duration::from_millis(60));
    println!(
        "Host load, first {first:?}, next {:?}, available MiB {}",
        host.sample(),
        memory.available >> 20
    );
    assert_eq!(Pressure::from_sample(None, None), Pressure::Elevated);
}

#[test]
fn both_cpu_and_available_memory_gate_work_and_wakes_do_not_bypass_recovery() {
    let ram = |available| Some(PhysicalMemory { total: 16 << 30, available });
    let busy = Pressure::from_sample(Some(97), ram(8 << 30));
    let low_ram = Pressure::from_sample(Some(5), ram(400 << 20));
    let elevated = Pressure::from_sample(Some(80), ram(8 << 30));
    let free = Pressure::from_sample(Some(20), ram(8 << 30));
    assert_eq!(
        [busy, low_ram, elevated, free],
        [Pressure::High, Pressure::High, Pressure::Elevated, Pressure::Low]
    );
    assert_eq!(Pressure::from_sample(Some(5), ram(2 << 30)), Pressure::Elevated);
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    let mut pace = Pacer::new(now);
    let full = pace.next(now, || free).expect("capacity");
    assert_eq!(pace.after_work(now, true), Duration::ZERO);
    assert!(pace.next(at(500), || busy).is_err());
    assert!(pace.next(at(501), || panic!("wake sampled too early")).is_err());
    assert!(pace.next(at(1000), || free).is_err());
    assert!(pace.next(at(1500), || low_ram).is_err());
    assert!(pace.next(at(2000), || elevated).is_err());
    let smaller = pace.next(at(2500), || free).expect("partial recovery");
    assert!(smaller.notes < full.notes && smaller.segments < full.segments);
    assert!(!pace.after_work(at(2500), true).is_zero());
    assert!(pace.next(at(2510), || panic!("wake skipped cooldown")).is_err());
    pace.next(at(3000), || free).expect("recovering");
    assert_eq!(pace.next(at(3500), || free).expect("full recovery").segments, full.segments);
}

#[test]
fn foreground_input_preserves_a_small_budget_and_resumes_after_two_idle_samples() {
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let mut pacer = Pacer::new(start);
    let normal = pacer.next(start, || Pressure::Low).expect("idle");
    for sample in 1..=3 {
        let now = at(500 * sample);
        pacer.interacting();
        let busy = pacer.next(now, || Pressure::Elevated).expect("foreground work");
        assert_eq!((busy.notes, busy.segments), (4, 8));
        assert_eq!(pacer.after_work(now, true), Duration::from_millis(250));
        assert!(pacer.next(now, || panic!("premature resample")).is_err());
    }
    assert_eq!(pacer.next(at(2000), || Pressure::Low).expect("one new sample").notes, 4);
    assert_eq!(pacer.next(at(2500), || Pressure::Low).expect("resume").notes, normal.notes);
    assert!(pacer.next(at(3000), || Pressure::High).is_err());
    pacer.interacting();
    assert!(pacer.next(at(3010), || panic!("premature resample")).is_err());
}

#[test]
fn a_long_note_yields_between_segment_batches_and_resumes_without_duplicate_work() {
    let temp = tempfile::tempdir().expect("private vault");
    let memory =
        MemoryService::new(VaultRoots::new(temp.path().join("notes"), temp.path().join("cache")));
    let vault = memory.global_vault().expect("global vault");
    let body = (0..140).map(|i| format!("Paragraph {i:03} about tests.\n\n")).collect::<String>();
    let segments = aura_memory_embedding::split(&body, 32).count();
    vault
        .write(
            &[MemoryWrite {
                path: WorkspacePath::parse("pacing.md").expect("path"),
                note: MemoryDocument {
                    metadata: MemoryMetadata::new(MemoryScope::Global, "fact".into()),
                    body,
                },
                expected_hash: None,
            }],
            &WriteActor::default(),
        )
        .expect("test note");
    let calls = Arc::new(AtomicUsize::new(0));
    let recorded = calls.clone();
    let source: Arc<dyn EmbeddingSource> = Arc::new(
        DeterministicSource::new("pacing", 2, 32, move |_: EmbeddingInput<'_>| {
            recorded.fetch_add(1, Ordering::Relaxed);
            Ok(vec![1.0, 0.0])
        })
        .expect("source"),
    );
    let engine = SemanticEngine::manual(move || Ok(Some(source.clone())), HybridProfile::default());
    engine.attach(&vault);
    let mut cursor = 0;
    let now = Instant::now();
    let mut pacer = Pacer::new(now);
    let first_batch = pacer.next(now, || Pressure::Low).expect("capacity");
    assert!(
        engine.tick(first_batch, &mut cursor),
        "a single sweep exhausted the whole long note before checking system load"
    );
    let first = calls.load(Ordering::Relaxed);
    assert!((1..=64).contains(&first), "unbounded work before the next pressure check: {first}");
    assert_eq!(vault.vector_coverage().covered, 0);
    assert!(vault.vector_coverage().pending);
    let throttled =
        pacer.next(now + Duration::from_millis(500), || Pressure::Elevated).expect("slow lane");
    assert!(engine.tick(throttled, &mut cursor));
    let delta = calls.load(Ordering::Relaxed) - first;
    assert!((1..=8).contains(&delta));
    engine.reconcile_now(&vault).expect("resume using cached vectors");
    assert_eq!(vault.vector_coverage().covered, 1);
    assert_eq!(calls.load(Ordering::Relaxed), segments);
}
