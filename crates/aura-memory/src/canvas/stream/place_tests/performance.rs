use super::*;
use std::fs;

#[test]
#[ignore = "Measures an optimized build in isolation"]
fn saves_forty_positions_in_a_large_canvas_within_fifty_ms() {
    const CIRCLES: usize = 10_000;
    const PLACED: usize = 500;
    const BATCH: usize = 40;
    const SAMPLES: usize = 40;

    let temp = tempfile::tempdir().expect("isolated benchmark Vault");
    let vault = temp.path().join("notes");
    fs::create_dir(&vault).expect("benchmark Vault directory");
    let mut ids = Vec::with_capacity(CIRCLES);
    for i in 0..CIRCLES {
        let metadata = MemoryMetadata::new(MemoryScope::Global, "experience".into());
        ids.push(GraphNodeId::Global { memory_id: metadata.id });
        let body = format!("# Synthetic note {i}\nCheck src/groups/group-{}.rs.", i / 2);
        let text = crate::render(&MemoryDocument { metadata, body }).expect("fixture Markdown");
        fs::write(vault.join(format!("note-{i}.md")), text).expect("benchmark note");
    }
    let memory = MemoryService::new(roots(temp.path(), &vault));
    memory.global_vault().expect("index benchmark Vault");
    memory.canvas_view(None, &[]).expect("prepare graph");
    while memory.advance_canvas().expect("publish graph") {}
    let ready = memory.canvas_view(None, &[]).expect("settled graph");
    assert_eq!(ready.nodes.len(), CIRCLES);
    assert!(!ready.pending);
    let mut view = View::attach(&memory, &[], GraphOpenRequest::default());
    assert_eq!(view.pull(&memory, &[]), CIRCLES);

    let initial = ids[..PLACED]
        .iter()
        .enumerate()
        .map(|(i, &node)| at(node, 0, 100. + i as f64, 200., i % 2 == 0))
        .collect();
    let saved = view.place(&memory, &[], initial).expect("save the starting positions");
    assert_eq!(saved.places.len(), PLACED);
    let mut saved = saved.places;
    let mut samples = Vec::with_capacity(SAMPLES);
    for n in 0..SAMPLES {
        let offset = (n * BATCH) % (PLACED - BATCH + 1);
        let current = &mut saved[offset..offset + BATCH];
        let places = current
            .iter()
            .map(|item| {
                let p = item.position;
                at(item.node, p.pin_revision.value(), p.x + 2., p.y + 3., p.fixed)
            })
            .collect();
        let start = Instant::now();
        let result = view.place(&memory, &[], places).expect("save one forty-circle batch");
        samples.push(start.elapsed());
        assert_eq!(result.places.len(), BATCH);
        current.copy_from_slice(&result.places);
    }
    let path = temp.path().join("memory-canvas-pins.v1.json");
    let bytes = fs::read(path).expect("read committed positions");
    let persisted: serde_json::Map<String, serde_json::Value> =
        serde_json::from_slice(&bytes).expect("committed JSON");
    assert_eq!(persisted.len(), PLACED);
    samples.sort_unstable();
    let percentile = |p: usize| samples[(p * samples.len()).div_ceil(100) - 1];
    let millis = |t: Duration| t.as_secs_f64() * 1000.;
    println!(
        "canvas place circles={CIRCLES} placed={PLACED} batch={BATCH} samples={SAMPLES} bytes={} p50_ms={:.2} p95_ms={:.2} max_ms={:.2}",
        bytes.len(),
        millis(percentile(50)),
        millis(percentile(95)),
        millis(percentile(100)),
    );
    assert!(percentile(95) <= Duration::from_millis(50), "canvas placement P95 exceeded 50 ms");
}
