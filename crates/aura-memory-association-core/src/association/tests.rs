use super::*;

fn chunk(id: u64, v: &[f32]) -> ChunkEmbedding {
    ChunkEmbedding {
        chunk_id: id,
        input_revision: 1,
        embedding_input_revision: 1,
        vector: v.to_vec(),
        token_count: 20,
        span: None,
    }
}
fn set(chunks: Vec<ChunkEmbedding>) -> ChunkSet {
    ChunkSet { space_id: "test-real-space".into(), note_input_revision: 1, chunks }
}
fn side(start: usize) -> TermSideEvidence {
    TermSideEvidence {
        surface_score: 0.95,
        rarity: 0.95,
        document_frequency: 2,
        documents: 1000,
        too_common: false,
        spans: vec![Utf8Span { field: TextField::Body, start, end: start + 6 }],
    }
}
fn term(name: &str, start: usize) -> SharedTermEvidence {
    SharedTermEvidence {
        canonical: name.into(),
        kind: SharedTermKind::Rare,
        left: side(start),
        right: side(start),
    }
}
fn batch(terms: Vec<SharedTermEvidence>) -> WordEvidenceBatch {
    WordEvidenceBatch {
        left_input_revision: 1,
        right_input_revision: 1,
        corpus_epoch: 1,
        terms,
        truncated: false,
    }
}
fn input<'a>(words: &'a WordEvidenceBatch, semantic: SemanticInput<'a>) -> AssociationInput<'a> {
    AssociationInput {
        left_input_revision: 1,
        right_input_revision: 1,
        words,
        semantic,
        context: ContextEvidence::default(),
        left_multiplier: 1.0,
        right_multiplier: 1.0,
        user_hidden: false,
        was_base_connected: false,
    }
}
fn empty_word_score() -> WordScore {
    score_shared_words(&batch(Vec::new()), &WordConfig::default()).expect("fixture result")
}

#[test]
fn single_chunk_preserves_positive_cosine_and_symmetry() {
    let a = set(vec![chunk(1, &[1.0, 0.0])]);
    let b = set(vec![chunk(2, &[0.8, 0.6])]);
    let cfg = MultiChunkConfig::default();
    let ab = score_chunks(&a, &b, 1, 1, &cfg, 1).expect("fixture result");
    let ba = score_chunks(&b, &a, 1, 1, &cfg, 1).expect("fixture result");
    assert!((ab.affinity - 0.8).abs() < 1e-6);
    assert!((ab.affinity - ba.affinity).abs() < 1e-12);
    assert_eq!(ab.distance_evaluations, 1);
}

#[test]
fn one_lucky_long_note_chunk_does_not_equal_max_similarity() {
    let a = set(vec![chunk(1, &[1.0, 0.0])]);
    let b = set((0..8).map(|i| chunk(i, if i == 0 { &[1.0, 0.0] } else { &[0.0, 1.0] })).collect());
    let result =
        score_chunks(&a, &b, 1, 1, &MultiChunkConfig::default(), 8).expect("fixture result");
    assert_eq!(result.best_pair.cosine, 1.0);
    assert!(result.affinity < 0.65);
    assert!((result.harmonic_coverage - 2.0 / 9.0).abs() < 1e-12);
}

#[test]
fn pair_budget_is_actual_matrix_work_and_sampling_is_explained() {
    let a = set((0..100).map(|i| chunk(i, &[1.0, 0.0])).collect());
    let b = a.clone();
    let cfg = MultiChunkConfig::default();
    assert_eq!(
        score_chunks(&a, &b, 1, 1, &cfg, 63).expect_err("invalid fixture input"),
        ScoreError::Budget { required: 64, available: 63 }
    );
    let result = score_chunks(&a, &b, 1, 1, &cfg, 64).expect("fixture result");
    assert_eq!(result.distance_evaluations, 64);
    assert!(result.sampled);
    assert_eq!(result.selected_left, 8);
    assert_eq!(result.total_left, 100);
    assert_eq!(representative_indices(100, 8).last(), Some(&99));
}

#[test]
fn changed_chunk_recomputes_only_its_row_and_matches_fresh_score() {
    let mut a = set(vec![chunk(1, &[1.0, 0.0]), chunk(2, &[0.0, 1.0]), chunk(3, &[1.0, 1.0])]);
    let b = set(vec![chunk(4, &[1.0, 0.0]), chunk(5, &[0.0, 1.0])]);
    let cfg = MultiChunkConfig::default();
    let (_, cache) = score_chunks_cached(&a, &b, 1, 1, &cfg, 6, None).expect("fixture result");
    a.note_input_revision = 2;
    a.chunks[1].input_revision = 2;
    a.chunks[1].embedding_input_revision = 2;
    a.chunks[1].vector = vec![0.6, 0.8];
    let (incremental, next) =
        score_chunks_cached(&a, &b, 2, 1, &cfg, 2, Some(&cache)).expect("fixture result");
    let full = score_chunks(&a, &b, 2, 1, &cfg, 6).expect("fixture result");
    assert_eq!(incremental.distance_evaluations, 2);
    assert_eq!(incremental.reused_distances, 4);
    assert_eq!(incremental.affinity, full.affinity);
    let (again, _) =
        score_chunks_cached(&a, &b, 2, 1, &cfg, 0, Some(&next)).expect("fixture result");
    assert_eq!(again.distance_evaluations, 0);
}

#[test]
fn vector_revision_space_finite_zero_and_dimension_guards() {
    let a = set(vec![chunk(1, &[1.0, 0.0])]);
    let cfg = MultiChunkConfig::default();
    let mut b = a.clone();
    b.note_input_revision = 2;
    assert_eq!(
        score_chunks(&a, &b, 1, 1, &cfg, 1).expect_err("invalid fixture input"),
        ScoreError::StaleInput
    );
    b = a.clone();
    b.chunks[0].embedding_input_revision = 0;
    assert_eq!(
        score_chunks(&a, &b, 1, 1, &cfg, 1).expect_err("invalid fixture input"),
        ScoreError::StaleChunk
    );
    b = a.clone();
    b.space_id = "another-space".into();
    assert_eq!(
        score_chunks(&a, &b, 1, 1, &cfg, 1).expect_err("invalid fixture input"),
        ScoreError::SpaceMismatch
    );
    b = set(vec![chunk(2, &[0.0, 0.0])]);
    assert_eq!(
        score_chunks(&a, &b, 1, 1, &cfg, 1).expect_err("invalid fixture input"),
        ScoreError::InvalidVector
    );
    b = set(vec![chunk(2, &[f32::NAN, 1.0])]);
    assert_eq!(
        score_chunks(&a, &b, 1, 1, &cfg, 1).expect_err("invalid fixture input"),
        ScoreError::InvalidVector
    );
    b = set(vec![chunk(2, &[1.0, 0.0, 0.0])]);
    assert_eq!(
        score_chunks(&a, &b, 1, 1, &cfg, 1).expect_err("invalid fixture input"),
        ScoreError::DimensionMismatch
    );
}

#[test]
fn strong_shared_rare_word_can_connect_low_vector_topics() {
    let words = batch(vec![term("周岚", 0)]);
    let a = set(vec![chunk(1, &[1.0, 0.0])]);
    let b = set(vec![chunk(2, &[0.0, 1.0])]);
    let chunks = MultiChunkConfig::default();
    let semantic = score_chunks(&a, &b, 1, 1, &chunks, 1).expect("fixture result");
    let cfg = AssociationConfig::experimental("test-real-space", &chunks);
    let result = score_association(&input(&words, SemanticInput::Ready(&semantic)), &cfg)
        .expect("fixture result");
    assert_eq!(result.semantic_affinity, Some(0.0));
    assert!(result.connected());
    assert!(result.rare_word_score > 0.9);
}

#[test]
fn common_words_cannot_accumulate_into_a_word_edge() {
    let mut terms = Vec::new();
    for i in 0..100 {
        let mut t = term(&format!("generic{i}"), i * 10);
        t.left.document_frequency = 900;
        t.right.document_frequency = 900;
        terms.push(t);
    }
    let words = batch(terms);
    let cfg = AssociationConfig::word_only();
    let result =
        score_association(&input(&words, SemanticInput::Disabled), &cfg).expect("fixture result");
    assert_eq!(result.rare_word_score, 0.0);
    assert!(!result.connected());
    assert_eq!(result.words.common_terms.len(), 100);
}

#[test]
fn independent_terms_aggregate_but_duplicates_and_overlap_do_not() {
    let mut a = term("Aster", 0);
    a.left.surface_score = 0.65;
    a.right.surface_score = 0.65;
    let mut b = term("Lumen", 10);
    b.left.surface_score = 0.65;
    b.right.surface_score = 0.65;
    let cfg = WordConfig::default();
    let one = score_shared_words(&batch(vec![a.clone()]), &cfg).expect("fixture result");
    let two = score_shared_words(&batch(vec![a.clone(), b]), &cfg).expect("fixture result");
    let duplicate =
        score_shared_words(&batch(vec![a.clone(), a.clone()]), &cfg).expect("fixture result");
    let mut nested = a.clone();
    nested.canonical = "Ast".into();
    let overlap = score_shared_words(&batch(vec![a, nested]), &cfg).expect("fixture result");
    assert!(two.strength > one.strength);
    assert_eq!(duplicate.strength, one.strength);
    assert_eq!(overlap.strength, one.strength);
    assert_eq!(duplicate.omitted_correlated_terms, 1);
}

#[test]
fn missing_pending_and_stale_embeddings_have_explicit_word_only_status() {
    let words = batch(vec![term("周岚", 0)]);
    let cfg = AssociationConfig::experimental("test-real-space", &MultiChunkConfig::default());
    let missing =
        score_association(&input(&words, SemanticInput::Missing), &cfg).expect("fixture result");
    let pending =
        score_association(&input(&words, SemanticInput::Pending), &cfg).expect("fixture result");
    assert!(missing.word_only_profile);
    assert_eq!(missing.semantic_health, SemanticHealth::Missing);
    assert!(pending.connected());
    assert_eq!(pending.decision, AssociationDecision::ProvisionalConnected);
    let a = set(vec![chunk(1, &[1.0, 0.0])]);
    let mut semantic =
        score_chunks(&a, &a, 1, 1, &MultiChunkConfig::default(), 1).expect("fixture result");
    semantic.left_input_revision = 99;
    let stale = score_association(&input(&words, SemanticInput::Ready(&semantic)), &cfg)
        .expect("fixture result");
    assert_eq!(stale.semantic_affinity, None);
    assert_eq!(stale.semantic_health, SemanticHealth::Stale);
}

#[test]
fn correction_has_priority_and_archive_undo_uses_base_hysteresis() {
    let mut t = term("Aster", 0);
    t.left.surface_score = 0.85;
    t.right.surface_score = 0.85;
    let words = batch(vec![t]);
    let cfg = AssociationConfig::word_only();
    let mut request = input(&words, SemanticInput::Disabled);
    request.was_base_connected = true;
    let before = score_association(&request, &cfg).expect("fixture result");
    assert!(before.connected());
    assert!(before.core_score < cfg.word_only_threshold_on);
    request.left_multiplier = 0.25;
    let archived = score_association(&request, &cfg).expect("fixture result");
    assert!(archived.base_accepted);
    assert_eq!(archived.decision, AssociationDecision::SuppressedByWeight);
    request.left_multiplier = 1.0;
    let restored = score_association(&request, &cfg).expect("fixture result");
    assert_eq!(before.association_score, restored.association_score);
    assert!(restored.connected());
    request.user_hidden = true;
    assert_eq!(
        score_association(&request, &cfg).expect("fixture result").decision,
        AssociationDecision::Hidden
    );
}

#[test]
fn context_does_not_open_an_otherwise_rejected_pair() {
    let words = batch(Vec::new());
    let cfg = AssociationConfig::word_only();
    let mut request = input(&words, SemanticInput::Disabled);
    request.context = ContextEvidence {
        writing_time: Some(1.0),
        engineering_path: Some(1.0),
        source_session: Some(1.0),
        user_tag: Some(1.0),
    };
    let score = score_association(&request, &cfg).expect("fixture result");
    assert!(!score.connected());
    assert_eq!(score.core_score, 0.0);
    assert_eq!(score.display_strength, 0.12);
}

#[test]
fn a10_different_primary_config_keys_veto_even_identical_vectors() {
    let chunks = MultiChunkConfig::default();
    let a = set(vec![chunk(1, &[1.0, 0.0])]);
    let semantic = score_chunks(&a, &a, 1, 1, &chunks, 1).expect("fixture result");
    let words = empty_word_score();
    let left = vec![TypedTarget {
        kind: TargetKind::ConfigurationKey,
        namespace: "repo/config".into(),
        value: "retry_count".into(),
        primary: true,
    }];
    let right = vec![TypedTarget { value: "timeout_seconds".into(), ..left[0].clone() }];
    let request = UpdateHintInput {
        left_input_revision: 1,
        right_input_revision: 1,
        same_vault: true,
        semantic: SemanticInput::Ready(&semantic),
        word_score: &words,
        lexical_overlap: 0.95,
        literal_content_equal: false,
        preservation_cue: false,
        left_targets: &left,
        right_targets: &right,
    };
    let cfg = UpdateHintConfig::experimental("test-real-space", &chunks);
    let result = score_update_hint(&request, &cfg).expect("fixture result");
    assert_eq!(result.decision, UpdateHintDecision::TypedTargetMismatch);
    assert!(!result.suggest());
    let same_target = UpdateHintInput { right_targets: &left, ..request };
    assert!(score_update_hint(&same_target, &cfg).expect("fixture result").suggest());
}

#[test]
fn a10_without_vectors_only_verified_literal_duplicate_is_a_hint() {
    let words = empty_word_score();
    let cfg = UpdateHintConfig::experimental("test-real-space", &MultiChunkConfig::default());
    let mut request = UpdateHintInput {
        left_input_revision: 1,
        right_input_revision: 1,
        same_vault: true,
        semantic: SemanticInput::Missing,
        word_score: &words,
        lexical_overlap: 0.95,
        literal_content_equal: false,
        preservation_cue: false,
        left_targets: &[],
        right_targets: &[],
    };
    assert_eq!(
        score_update_hint(&request, &cfg).expect("fixture result").decision,
        UpdateHintDecision::Insufficient
    );
    request.literal_content_equal = true;
    assert_eq!(
        score_update_hint(&request, &cfg).expect("fixture result").decision,
        UpdateHintDecision::LiteralDuplicateReview
    );
}

#[test]
fn a10_stale_word_evidence_cannot_supply_an_anchor() {
    let mut words = empty_word_score();
    words.left_input_revision = 99;
    let cfg = UpdateHintConfig::experimental("test-real-space", &MultiChunkConfig::default());
    let request = UpdateHintInput {
        left_input_revision: 1,
        right_input_revision: 1,
        same_vault: true,
        semantic: SemanticInput::Missing,
        word_score: &words,
        lexical_overlap: 1.0,
        literal_content_equal: true,
        preservation_cue: false,
        left_targets: &[],
        right_targets: &[],
    };
    assert_eq!(
        score_update_hint(&request, &cfg).expect_err("invalid fixture input"),
        ScoreError::StaleInput
    );
}

#[test]
fn word_visit_budget_is_not_just_a_limit_on_returned_terms() {
    let words = batch((0..200).map(|i| term(&format!("Term{i}"), i * 10)).collect());
    let config = WordConfig { max_terms_visited: 16, ..WordConfig::default() };
    let score = score_shared_words(&words, &config).expect("fixture result");
    assert_eq!(score.visited_terms, 16);
    assert_eq!(score.independent_terms.len(), 4);
    assert!(score.truncated);
}
#[test]
fn unchanged_statement_is_a_conservative_abstention_not_an_update() {
    assert!(has_preservation_cue("新增访客规则，不影响现有桌面缓存规则。"));
    assert!(has_preservation_cue("Daily checks still apply."));
    assert!(!has_preservation_cue("新的规则替换以前的设定。"));
    let words = empty_word_score();
    let cfg = UpdateHintConfig::experimental("test-real-space", &MultiChunkConfig::default());
    let request = UpdateHintInput {
        left_input_revision: 1,
        right_input_revision: 1,
        same_vault: true,
        semantic: SemanticInput::Missing,
        word_score: &words,
        lexical_overlap: 1.,
        literal_content_equal: false,
        preservation_cue: true,
        left_targets: &[],
        right_targets: &[],
    };
    assert_eq!(
        score_update_hint(&request, &cfg).expect("fixture result").decision,
        UpdateHintDecision::PreservationCue
    );
    let duplicate = UpdateHintInput { literal_content_equal: true, ..request };
    assert_eq!(
        score_update_hint(&duplicate, &cfg).expect("fixture result").decision,
        UpdateHintDecision::LiteralDuplicateReview
    );
}

#[test]
fn profile_fingerprints_cover_thresholds_and_aggregation() {
    let chunks = MultiChunkConfig::default();
    let mut config = AssociationConfig::experimental("space", &chunks);
    let first = config.fingerprint();
    config.word_only_threshold_on -= 0.01;
    assert_ne!(first, config.fingerprint());
    let mut changed_chunks = chunks.clone();
    changed_chunks.top_two_weight = 0.6;
    assert_ne!(chunks.fingerprint(), changed_chunks.fingerprint());
}
