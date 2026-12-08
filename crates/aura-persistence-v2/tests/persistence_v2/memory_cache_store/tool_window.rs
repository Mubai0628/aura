use aura_memory_domain::{MemoryDocument, MemoryMetadata, MemoryScope, MemoryStatus, VaultScope};
use aura_persistence_v2::{
    memory::{IndexedFile, MemoryIndex, MemorySearch},
    retrieval::QueryTerms,
};

fn note(path: &str, category: &str, body: &str, status: MemoryStatus) -> IndexedFile {
    let mut metadata = MemoryMetadata::new(MemoryScope::Global, category.into());
    metadata.status = status;
    IndexedFile {
        path: path.into(),
        hash: format!("{path}-{body}"),
        note: Some(MemoryDocument { metadata, body: body.into() }),
        invalid_reason: None,
        stamp: None,
    }
}

#[test]
fn tool_window_matches_fresh_ranks_and_observes_filters_limits_and_both_kinds_of_commit()
-> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let db = temp.path().join("rank.db");
    let mut writer = MemoryIndex::open(&db, "temporary-global", VaultScope::Global)?;
    let seed = [
        note("a.md", "rules", "# Orchid\nOrchid validation.", MemoryStatus::Active),
        note("b.md", "conventions", "# Guide\nOrchid notation.", MemoryStatus::Active),
        note("c.md", "rules", "# Orchid\nArchived Orchid.", MemoryStatus::Archived),
    ];
    writer.replace_all(&seed)?;
    let reader = MemoryIndex::open_recall_reader(&db)?;
    let check = |index: &MemoryIndex,
                 request: &MemorySearch,
                 limit|
     -> Result<Vec<String>, Box<dyn std::error::Error>> {
        let terms = QueryTerms::new(&request.query);
        let rows = |v: Vec<aura_persistence_v2::memory::RankedCandidate>| {
            v.into_iter()
                .map(|c| (c.path, c.title, c.hash, c.excerpt, c.score.to_bits()))
                .collect::<Vec<_>>()
        };
        let fresh = rows(index.ranked_candidates(request, &terms, limit)?);
        for _ in 0..2 {
            assert_eq!(rows(index.ranked_tool_candidates(request, &terms, limit)?), fresh);
        }
        Ok(fresh.into_iter().map(|row| row.0).collect())
    };
    let active = MemorySearch { query: "Orchid".into(), ..Default::default() };
    assert_eq!(check(&reader, &active, 20)?.len(), 2);
    assert_eq!(check(&reader, &active, 1)?.len(), 1);
    assert_eq!(
        check(&reader, &MemorySearch { query: "Guide".into(), ..active.clone() }, 20)?,
        ["b.md"]
    );
    assert_eq!(
        check(&reader, &MemorySearch { include_inactive: true, ..active.clone() }, 20)?.len(),
        3
    );
    assert_eq!(
        check(&reader, &MemorySearch { category: Some("rules".into()), ..active.clone() }, 20)?,
        ["a.md"]
    );
    assert_eq!(check(&reader, &active, 20)?, check(&writer, &active, 20)?);
    writer.update_files(
        &[note("fresh.md", "rules", "# Orchid latest", MemoryStatus::Active)],
        &["a.md".into()],
    )?;
    for index in [&reader, &writer] {
        let hits = check(index, &active, 20)?;
        assert!(hits.contains(&"fresh.md".to_owned()) && !hits.contains(&"a.md".to_owned()));
    }
    writer.replace_all(&[note("only.md", "rules", "# Amber", MemoryStatus::Active)])?;
    assert!(check(&reader, &active, 20)?.is_empty());
    assert_eq!(check(&reader, &MemorySearch { query: "Amber".into(), ..active }, 20)?, ["only.md"]);
    Ok(())
}
