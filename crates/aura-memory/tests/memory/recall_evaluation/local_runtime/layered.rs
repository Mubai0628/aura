use super::{
    assets::StudyResult,
    fixtures::{Corpus, Topic, fixture},
    quality::{evaluate, print_quality},
};
use aura_memory::{MemorySearch, recall};
use serde_json::json;
use std::fs;

#[test]
fn merged_regression_rejects_isolated_matches_in_another_subject() -> StudyResult<()> {
    let mut topics = Vec::new();
    for name in ["development.json", "holdout.json"] {
        topics.extend(serde_json::from_slice::<Vec<Topic>>(&fs::read(fixture(name))?)?);
    }
    let corpus = Corpus::stage(&topics)?;
    let result = evaluate(&corpus, &topics, true)?;
    print_quality("regression", "literal", None, &result, None, true);
    let metrics = result.observation();
    assert_eq!(metrics["unrelated_zero"], json!([6, 6]));
    assert!(metrics["at_3"]["evidence"][0].as_u64().expect("evidence count") >= 10);
    Ok(())
}

#[test]
fn client_materials_require_a_recipient_and_a_current_rule() -> StudyResult<()> {
    let topics: Vec<Topic> = serde_json::from_value(json!([{
        "id":"outbound",
        "notes":[
            {"vault":"project-a","path":"rules/recipient.md","body":"交给甲方的材料，名称统一用 QS- 开头，末行写校对人。"},
            {"vault":"project-a","path":"rules/removed.md","body":"客户周报命名使用 OLD-。","status":"superseded"},
            {"vault":"project-b","path":"rules/recipient.md","body":"交给客户的周报文件名以 ELSE- 开头。"},
            {"vault":"project-a","path":"rules/visitor.md","body":"客户参观时，在前台登记车牌。"},
            {"vault":"global","path":"labels.md","body":"生鲜食品的周转箱要在两天内归还。"},
            {"vault":"project-a","path":"rules/draft.md","body":"内部草稿不写署名。"}
        ],
        "cases":[]
    }]))?;
    let corpus = Corpus::stage(&topics)?;
    let out = "把进展整理成一份给客户看的周报。";
    let cases = [
        (out, vec!["rules/recipient.md"]),
        ("整理内部草稿，取消发给客户的周报。", vec!["rules/draft.md"]),
        ("客户参观时怎么登记车牌？", vec!["rules/visitor.md"]),
        ("港湾附近有几种水鸟？", vec![]),
    ];
    let mut mismatches = Vec::new();
    for (query, wanted) in cases {
        let request = MemorySearch { query: query.into(), limit: Some(12), ..Default::default() };
        let result = recall::search(&[&corpus.vaults[0], &corpus.vaults[2]], &request, &[], None);
        assert!(!result.incomplete && !result.semantic_requested);
        let paths = result.hits.iter().map(|hit| hit.note.path.as_str()).collect::<Vec<_>>();
        println!("client_delivery query={query} expected={wanted:?} actual={paths:?}");
        if paths != wanted {
            mismatches.push((query, paths.join(",")));
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:?}");
    let history =
        MemorySearch {
            query: "客户周报命名".into(), include_inactive: true, ..Default::default()
        };
    assert!(
        corpus.vaults[0].search(&history)?.hits.iter().any(|hit| hit.path == "rules/removed.md")
    );
    let automatic = recall::search(&[&corpus.vaults[0]], &history, &[], None);
    assert!(!automatic.hits.iter().any(|hit| hit.note.path == "rules/removed.md"));
    Ok(())
}

#[test]
#[cfg(feature = "test-fixtures")]
fn direct_format_or_a_verified_handoff_outweigh_incidental_conventions() -> StudyResult<()> {
    use aura_memory::recall::{DeliveryFocus, RecallTrial};
    let topics: Vec<Topic> = serde_json::from_value(json!([{
        "id":"recipient-evidence",
        "notes":[
            {"vault":"project-a","path":"rules/generic.md","body":"# 工作文件\n交给甲方的材料必须加短标题。"},
            {"vault":"project-a","path":"rules/layout.md","body":"# Atlas 排版\n交付文档页眉必须写项目号。"},
            {"vault":"project-a","path":"rules/rotation.md","body":"# 场地交接\n演出换班时到门口签字。"},
            {"vault":"project-a","path":"rules/transfer.md","body":"# Design handover\nInclude editable mockups and the list of fonts."}
        ],"cases":[]
    }]))?;
    let corpus = Corpus::stage(&topics)?;
    let allowed = [&*corpus.vaults[0]];
    let covered =
        MemorySearch { query: "给客户准备 Atlas 的报告。".into(), ..Default::default() };
    let focus = DeliveryFocus::current(Some(&covered.query), []);
    let resolved = RecallTrial::Expired.search(&allowed, &covered, focus);
    assert!(!resolved.incomplete);
    assert_eq!(resolved.hits.len(), 1);
    assert_eq!(resolved.hits[0].note.path, "rules/layout.md");
    let request = MemorySearch {
        query: "原型图交接给开发时要附什么？".into(),
        limit: Some(1),
        ..Default::default()
    };
    let result = recall::search(&allowed, &request, &[], None);
    assert_eq!(result.hits.len(), 1);
    assert_eq!(result.hits[0].note.path, "rules/transfer.md");
    Ok(())
}

#[cfg(feature = "test-fixtures")]
#[test]
fn expiry_does_not_discard_or_cache_the_verified_base() -> StudyResult<()> {
    use aura_memory::recall::{DeliveryFocus, RecallFailureKind, RecallTrial};
    let topics: Vec<Topic> = serde_json::from_value(json!([{
        "id":"deadline",
        "notes":[
            {"vault":"project-a","path":"facts/stats.md","body":"# 项目进展\n本周完成了初稿。"},
            {"vault":"project-a","path":"rules/recipient.md","body":"交给甲方的材料要注明负责人。"}
        ],
        "cases":[]
    }]))?;
    let corpus = Corpus::stage(&topics)?;
    let allowed = [&*corpus.vaults[0]];
    let request = MemorySearch {
        query: "整理项目进展，写一份给客户的简报。".into(),
        ..Default::default()
    };
    let focus = DeliveryFocus::current(Some(&request.query), []);
    let expired = RecallTrial::Expired.search(&allowed, &request, focus);
    assert!(expired.incomplete && expired.cached().is_none());
    assert_eq!(expired.failures[0].kind, RecallFailureKind::ExpansionTimeout);
    assert_eq!(expired.hits[0].note.path, "facts/stats.md");
    let recovered = recall::search(&allowed, &request, &[], None);
    assert!(!recovered.incomplete);
    assert_eq!(recovered.hits[0].note.path, "facts/stats.md");
    assert!(recovered.hits.iter().any(|hit| hit.note.path == "rules/recipient.md"));
    let already_covered = MemorySearch {
        query: "把给客户的材料交给甲方，注明负责人。".into(),
        ..Default::default()
    };
    let sufficient = RecallTrial::Expired.search(&allowed, &already_covered, focus);
    assert!(!sufficient.incomplete);
    assert_eq!(sufficient.hits[0].note.path, "rules/recipient.md");
    Ok(())
}

#[test]
fn only_the_current_task_can_trigger_the_extra_local_lookup() -> StudyResult<()> {
    use aura_memory::recall::{DeliveryFocus, association_query, search_for_task};
    let topics: Vec<Topic> = serde_json::from_value(json!([{
        "id":"current",
        "notes":[
            {"vault":"project-a","path":"conventions/review.md","body":"交给甲方的材料必须写明复核人。"}
        ],
        "cases":[]
    }]))?;
    let corpus = Corpus::stage(&topics)?;
    let allowed = [&*corpus.vaults[0]];
    let request = "整理进展，给客户准备简报。";
    for (current, task, recent, expected) in [
        ("继续", Some(request), None, 1),
        ("港口天气呢？", None, Some(request), 0),
        ("取消对外交付，只写内部草稿。", Some(request), Some(request), 0),
        ("你好", None, None, 0),
    ] {
        let search = MemorySearch {
            query: association_query(Some(current), task, recent),
            ..Default::default()
        };
        let result = search_for_task(
            &allowed,
            &search,
            &[],
            None,
            DeliveryFocus::current(Some(current), task),
        );
        assert_eq!(result.hits.len(), expected, "{current}");
        assert!(!result.incomplete && !result.semantic_requested);
    }
    Ok(())
}

#[test]
fn an_expansion_uses_no_additional_vector_request_and_rechecks_the_file() -> StudyResult<()> {
    use aura_memory::{
        MemoryStatus, MemoryWrite,
        semantic::{HybridProfile, SemanticEngine},
    };
    use aura_memory_embedding::{
        EmbeddingInput, EmbeddingKind, EmbeddingSource, fixture::DeterministicSource,
    };
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    let fixture = crate::support::Fixture::project();
    let path = "rules/acme.md";
    let mut note = fixture.write(path, "# 对外交件\n交给甲方的材料必须以批次号命名。");
    let versions = fixture.vault.write(std::slice::from_ref(&note), &crate::support::actor())?;
    let count = Arc::new(AtomicUsize::new(0));
    let seen = count.clone();
    let source: Arc<dyn EmbeddingSource> = Arc::new(DeterministicSource::new(
        "one-vector",
        2,
        512,
        move |input: EmbeddingInput<'_>| {
            if matches!(input.kind, EmbeddingKind::Query) {
                seen.fetch_add(1, Ordering::Relaxed);
                Ok(vec![0.0, 1.0])
            } else {
                Ok(vec![1.0, 0.0])
            }
        },
    )?);
    let engine = SemanticEngine::manual(move || Ok(Some(source.clone())), HybridProfile::default());
    engine.attach(&fixture.vault);
    engine.reconcile_now(&fixture.vault)?;
    let query = MemorySearch { query: "准备给客户的周报。".into(), ..Default::default() };
    let search = |cached| recall::search(&[&fixture.vault], &query, &[], cached);
    let first = search(None);
    assert!(!first.incomplete && first.semantic_requested);
    assert_eq!(first.hits[0].note.path, path);
    assert_eq!(count.load(Ordering::Relaxed), 1);
    let cached = search(first.cached());
    assert_eq!(cached.hits[0].note.hash, versions[0]);
    assert_eq!(count.load(Ordering::Relaxed), 1);
    note.note.metadata.status = MemoryStatus::Forgotten;
    let forgotten = MemoryWrite { expected_hash: Some(versions[0].clone()), ..note };
    fixture.vault.write(&[forgotten], &crate::support::actor())?;
    let changed = search(first.cached());
    assert!(changed.hits.is_empty());
    Ok(())
}
