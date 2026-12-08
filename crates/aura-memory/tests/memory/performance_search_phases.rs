use aura_domain_common::WorkspaceId;
use aura_memory::{MemorySearch, Vault, VaultScope, parse};
use aura_persistence_core::Connection;
use aura_persistence_v2::{
    memory::{IndexedFile, MemoryIndex},
    retrieval::QueryTerms,
};
use std::{
    fs,
    hint::black_box,
    time::{Duration, Instant},
};

use crate::support::synthetic_vault as corpus;

#[test]
#[ignore = "profiles the old tool search stages on a synthetic Vault"]
fn profile_search_stages() {
    let temp = tempfile::tempdir().expect("TEMP");
    let root = temp.path().join("vault");
    let cache = temp.path().join("index/vault.db");
    let scope = VaultScope::Project { workspace_id: WorkspaceId::new() };
    let vault = Vault::open(root.clone(), scope, &cache).expect("empty fixture");
    let digest = corpus::generate(&root, 10_000, |_| {});
    println!("corpus=10000 setup=untimed_index_population digest={digest}");
    let files = (0..10_000)
        .map(|ordinal| {
            let path = format!("ledger-{ordinal:05}.md");
            let bytes = fs::read_to_string(root.join(&path)).expect("fixture Markdown");
            IndexedFile {
                path,
                hash: blake3::hash(bytes.as_bytes()).to_hex().to_string(),
                note: Some(parse(&bytes).expect("fixture note")),
                invalid_reason: None,
                stamp: None,
            }
        })
        .collect::<Vec<_>>();
    MemoryIndex::open(&cache, vault.identity(), scope)
        .expect("owned cache")
        .replace_all(&files)
        .expect("populate the index outside timing");
    let reader = MemoryIndex::open_recall_reader(&cache).expect("index reader");
    let raw = Connection::open(&cache).expect("SQL timing connection");
    let request =
        MemorySearch { query: corpus::QUERY.into(), limit: Some(20), ..Default::default() };
    let terms = QueryTerms::new(&request.query);
    let winners = reader.ranked_candidates(&request, &terms, 80).expect("ranked notes");
    let winners = &winners[..20];
    let hits = winners
        .iter()
        .map(|row| reader.recall_metadata(row).expect("metadata").expect("selected entry"))
        .collect::<Vec<_>>();
    let aliases = QueryTerms::new("Provision Register");
    let mut phases = [const { Vec::<Duration>::new() }; 5];
    for _ in 0..20 {
        let start = Instant::now();
        let rows = fts_candidates(&raw, &terms, 80);
        let alias_rows = fts_candidates(&raw, &aliases, 16);
        phases[0].push(start.elapsed());

        let start = Instant::now();
        for (terms, rows) in [(&terms, &rows), (&aliases, &alias_rows)] {
            for (title, path, body) in rows {
                black_box(terms.passage(&format!("{title}\n{path}"), body, 400));
            }
        }
        phases[1].push(start.elapsed());

        let start = Instant::now();
        for row in winners {
            black_box(reader.recall_metadata(row).expect("metadata"));
        }
        phases[2].push(start.elapsed());

        let start = Instant::now();
        for (row, note) in winners.iter().zip(&hits) {
            black_box(reader.related_notes(&row.path, note.id, false).expect("relations"));
        }
        phases[3].push(start.elapsed());

        let start = Instant::now();
        let result = vault.search(&request).expect("tool search");
        black_box(serde_json::to_value(&result).expect("encode tool hits"));
        phases[4].push(start.elapsed());
    }
    for (name, samples) in
        ["fts", "passage", "metadata", "relations", "tool"].into_iter().zip(&mut phases)
    {
        samples.sort_unstable();
        println!(
            "stage={name} samples=20 p50_ms={:.2} p95_ms={:.2}",
            samples[9].as_secs_f64() * 1000.0,
            samples[18].as_secs_f64() * 1000.0
        );
    }
}

fn fts_candidates(
    db: &Connection,
    terms: &QueryTerms,
    limit: u32,
) -> Vec<(String, String, String)> {
    db.prepare(
        "SELECT e.title,e.relative_path,f.body FROM memory_fts f
         JOIN memory_entries e ON e.relative_path=f.relative_path
         WHERE memory_fts MATCH ?1 AND e.valid=1
         AND e.status NOT IN ('forgotten','archived','superseded')
         ORDER BY f.rank LIMIT ?2",
    )
    .expect("ranked FTS statement")
    .query_map((terms.fts(), limit), |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
    .expect("ranked rows")
    .collect::<Result<_, _>>()
    .expect("candidate bodies")
}
