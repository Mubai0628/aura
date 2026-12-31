//! Side-by-side timing for the optional lookup. The existing four post-write gates are
//! measured separately on their historical fixture without this additional foreground load.
use super::assets::StudyResult;
use crate::support::{actor, synthetic_vault};
use aura_domain_common::WorkspaceId;
use aura_memory::{
    MemorySearch, MemoryWrite, Vault, VaultScope,
    recall::{ASSOCIATION_MAX_CANDIDATES, DeliveryFocus, RecallTrial, association_note_fragments},
};
use serde_json::json;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const TRIALS: [RecallTrial; 4] =
    [RecallTrial::Legacy, RecallTrial::Literal, RecallTrial::Expanded, RecallTrial::Ranked];
const PROBES: [(&str, &str, bool); 3] = [
    ("direct", "查看甲方交件的命名要求。", true),
    ("implicit", "把进展整理成给客户看的周报。", true),
    ("unrelated", "港湾附近有几种水鸟？", false),
];

#[derive(Default)]
struct Summary {
    samples: Vec<Duration>,
    bytes: usize,
    qualified: usize,
    noise: usize,
    incomplete: usize,
    semantic: usize,
}

#[test]
#[ignore = "single host measurement of cold readers, warm readers, writes and concurrent traffic"]
fn profile_delivery_retrieval_at_capacity() -> StudyResult<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("project");
    let digest = synthetic_vault::generate(&root, 10_000, |_| {});
    let scope = VaultScope::Project { workspace_id: WorkspaceId::new() };
    let vault = Vault::open(root, scope, &temp.path().join("cache/memory.db"))?;
    let original = vault.read_path(&synthetic_vault::EDITED_PATH.parse()?)?;
    let mut hash = original.hash;
    let mut serial = 0;
    let mut rewrite = || -> StudyResult<()> {
        serial += 1;
        let mut note = original.note.clone();
        note.body =
            format!("# 甲方交件\n交给甲方的材料命名统一加 CZ-，末行写复核人。修订 {serial}。");
        let write =
            MemoryWrite { path: original.path.clone(), note, expected_hash: Some(hash.clone()) };
        hash = vault.write(&[write], &actor())?.remove(0);
        Ok(())
    };
    rewrite()?;
    println!(
        "delivery_corpus base_blake3={digest} size=10000 replaced={}",
        synthetic_vault::EDITED_PATH
    );

    for state in ["cold_reader", "warm_reader", "after_write", "busy"] {
        let mut stats: [[Summary; 3]; 4] = Default::default();
        let running = Arc::new(AtomicBool::new(true));
        let background = (state == "busy").then(|| {
            let running = Arc::clone(&running);
            let vault = Arc::clone(&vault);
            let (notify, wait) = std::sync::mpsc::sync_channel(0);
            let worker = std::thread::spawn(move || {
                let request = MemorySearch {
                    query: synthetic_vault::QUERY.into(),
                    limit: Some(20),
                    ..Default::default()
                };
                let mut count = 0;
                while running.load(Ordering::Acquire) {
                    let found = vault.search(&request).expect("background retrieval");
                    assert!(!found.incomplete && !found.hits.is_empty());
                    count += 1;
                    if count == 1 {
                        notify.send(()).expect("foreground");
                    }
                }
                count
            });
            wait.recv().expect("concurrent reader started");
            worker
        });
        let measurements = (|| -> StudyResult<()> {
            for sample in 0..20 {
                for ordinal in 0..TRIALS.len() {
                    let i = (ordinal + sample) % TRIALS.len();
                    if state == "after_write" {
                        rewrite()?;
                    }
                    for (j, &(_, query, positive)) in PROBES.iter().enumerate() {
                        if state == "cold_reader" {
                            vault.reset_test_recall_reader();
                        }
                        let request = MemorySearch {
                            query: query.into(),
                            limit: Some(ASSOCIATION_MAX_CANDIDATES as u32),
                            ..Default::default()
                        };
                        let start = Instant::now();
                        let result = TRIALS[i].search(
                            &[&vault],
                            &request,
                            if TRIALS[i] == RecallTrial::Legacy {
                                DeliveryFocus::default()
                            } else {
                                DeliveryFocus::current(Some(query), [])
                            },
                        );
                        let summary = &mut stats[i][j];
                        summary.samples.push(start.elapsed());
                        summary.incomplete += usize::from(result.incomplete);
                        summary.semantic += usize::from(result.semantic_requested);
                        for hit in &result.hits {
                            let expected =
                                positive && hit.note.path == synthetic_vault::EDITED_PATH;
                            summary.qualified += usize::from(expected);
                            summary.noise += usize::from(!expected);
                        }
                        if !result.hits.is_empty() {
                            summary.bytes += serde_json::to_vec(&association_note_fragments(
                                &result.hits,
                                &result.partners,
                            ))?
                            .len();
                        }
                    }
                }
            }
            Ok(())
        })();
        running.store(false, Ordering::Release);
        let concurrent =
            background.map(|worker| worker.join().expect("background lookup")).unwrap_or(0);
        measurements?;
        let counters = aura_windows_platform::current_process_working_set()?;
        for (trial, groups) in TRIALS.iter().zip(stats) {
            for ((probe, _, _), mut summary) in PROBES.iter().zip(groups) {
                summary.samples.sort_unstable();
                let ms = |i: usize| summary.samples[i].as_secs_f64() * 1000.0;
                println!(
                    "delivery_timing {}",
                    json!({
                        "state":state, "layer":format!("{trial:?}"), "probe":probe,
                        "samples":summary.samples.len(), "p50_ms":ms(9), "p95_ms":ms(18), "max_ms":ms(19),
                        "evidence":summary.qualified, "interference":summary.noise, "incomplete":summary.incomplete,
                        "semantic_requests":summary.semantic, "note_fragment_bytes":summary.bytes,
                        "working_set_bytes":counters.working_set_bytes, "process_peak_bytes":counters.peak_working_set_bytes,
                        "concurrent_searches":concurrent,
                    })
                );
                assert_eq!(summary.semantic, 0);
            }
        }
    }
    Ok(())
}
