use super::*;

#[derive(Default)]
pub(super) struct Samples {
    durations: Vec<Duration>,
    input_bytes: usize,
    semantic_queries: usize,
}

impl Samples {
    pub(super) fn push(&mut self, elapsed: Duration, bytes: usize, semantic: bool) {
        self.durations.push(elapsed);
        self.input_bytes += bytes;
        self.semantic_queries += usize::from(semantic);
    }

    pub(super) fn report(&self) -> serde_json::Value {
        let mut all = self.durations.clone();
        all.sort_unstable();
        let percentile_ms = |p: usize| {
            let rank = (all.len() * p).div_ceil(100).saturating_sub(1);
            all.get(rank).map(|d| d.as_secs_f64() * 1_000.0)
        };
        let counters = aura_windows_platform::current_process_working_set().ok();
        json!({
            "samples": all.len(),
            "p50_ms": percentile_ms(50), "p95_ms": percentile_ms(95), "max_ms": percentile_ms(100),
            "note_fragment_bytes": self.input_bytes,
            "semantic_queries_in_replay": self.semantic_queries,
            "working_set_bytes": counters.as_ref().map(|c| c.working_set_bytes),
            "process_peak_bytes": counters.as_ref().map(|c| c.peak_working_set_bytes),
        })
    }
}

#[cfg(feature = "test-fixtures")]
pub(in crate::recall_evaluation::local_runtime) fn compare_layers(
    corpus: &Corpus,
    topics: &[Topic],
    split: &str,
) -> StudyResult<Quality> {
    use aura_memory::recall::RecallTrial;

    let mut layers = Vec::new();
    for (name, trial) in [
        ("legacy", RecallTrial::Legacy),
        ("filtered", RecallTrial::Literal),
        ("expanded", RecallTrial::Expanded),
        ("ranked", RecallTrial::Ranked),
    ] {
        let mut quality = Quality::default();
        for probe in topics.iter().flat_map(|topic| &topic.cases) {
            evaluate_probe(&mut quality, probe, corpus, true, false, |allowed, request, focus| {
                trial.search(allowed, request, focus)
            })?;
        }
        print_quality(split, name, None, &quality, None, true);
        assert_eq!(quality.samples.semantic_queries, 0);
        for rank in &quality.ranks {
            assert_eq!((rank.outside, rank.wrong_old, rank.duplicates), (0, 0, 0));
        }
        layers.push((name, quality));
    }
    let first_evidence = topics
        .iter()
        .flat_map(|topic| &topic.cases)
        .filter(|probe| !probe.expected.is_empty())
        .map(|probe| {
            let first = layers.iter().find(|(_, quality)| {
                probe.expected.iter().all(|expected| quality.by_case[&probe.id].contains(expected))
            });
            (probe.id.clone(), first.map(|(phase, _)| *phase))
        })
        .collect::<BTreeMap<_, _>>();
    println!("layer_coverage {}", json!({"split":split, "first_evidence":first_evidence}));
    let (_, ranked) = layers.pop().expect("production pipeline");
    if split == "development" {
        assert_eq!(ranked.unrelated_zero, ranked.unrelated, "unrelated question returned evidence");
        for slot in [0, 2] {
            let before = &layers[0].1.ranks[slot];
            let after = &ranked.ranks[slot];
            let expanded = &layers[2].1.ranks[slot];
            assert!(after.evidence > before.evidence, "no overall gain at {}", LIMITS[slot]);
            assert!(
                after.evidence >= expanded.evidence && after.interference <= expanded.interference,
                "reranking lost evidence or added noise at {}",
                LIMITS[slot]
            );
            assert!(
                after.interference * before.returned.max(1)
                    <= before.interference * after.returned.max(1)
            );
        }
    }
    Ok(ranked)
}
