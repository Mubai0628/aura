use crate::{
    Edge, EvidenceSpan, Facet, Note, Pair, Policy, Relation, SegmentPair, SharedWord,
    VectorEvidence, evidence::Corpus,
};
use aura_memory_association_core::{
    FrozenConfig,
    association::{
        self as score, AssociationInput, ContextEvidence, ScoreError, SemanticInput, Utf8Span,
        WordEvidenceBatch,
    },
};
use std::collections::{BTreeMap, BTreeSet};

type StatementStrength = (bool, f64);

pub(crate) fn evaluate(
    a: &Note,
    b: &Note,
    corpus: &Corpus,
    policy: &Policy,
    fingerprint: &str,
    incumbent: Option<&Facet>,
    segments: &mut crate::segments::SegmentCache,
) -> (Edge, Option<StatementStrength>) {
    let mut edge = explicit_edge(a, b, fingerprint);
    let (left, right) = if edge.pair.0 == a.key { (a, b) } else { (b, a) };
    let mut inferred = None;
    if left.active
        && right.active
        && let Some((facet, change)) = association(left, right, corpus, policy, incumbent, segments)
    {
        inferred = change;
        if let Some(facet) = facet {
            edge.auto.insert(Relation::Association, facet);
        }
    }
    (edge, inferred)
}

pub(crate) fn explicit_edge(a: &Note, b: &Note, fingerprint: &str) -> Edge {
    let pair = Pair::new(&a.key, &b.key);
    let (left, right) = if pair.0 == a.key { (a, b) } else { (b, a) };
    let mut edge = Edge {
        pair,
        left_hash: left.content_hash.clone(),
        right_hash: right.content_hash.clone(),
        vector_stamps: [left.vector.revision().to_owned(), right.vector.revision().to_owned()],
        fingerprint: fingerprint.to_owned(),
        auto: BTreeMap::new(),
        explicit: BTreeSet::new(),
    };
    for (source, target, direction) in [(left, right, true), (right, left, false)] {
        for link in &source.explicit {
            if link.target == target.key {
                edge.explicit.insert((link.kind, direction));
            }
        }
    }
    edge
}

pub fn recommend_revision(
    a: &Note,
    b: &Note,
    profile: &crate::TopicPolicy,
) -> Option<score::UpdateHintScore> {
    let config = FrozenConfig::embedded();
    let left = a.text.as_deref()?;
    let right = b.text.as_deref()?;
    let mut corpus = Corpus::default();
    corpus.update(&a.key, None, Some(left));
    corpus.update(&b.key, None, Some(right));
    let revisions = [a.version, b.version];
    let terms = corpus.evidence((&a.key, left), (&b.key, right), revisions, true);
    let words = score::score_shared_words(&terms, &config.association(None).words).ok()?;
    let chunks = crate::segments::SegmentCache::default().score(a, b, &profile.space)?.ok()?;
    let result = score::score_update_hint(
        &score::UpdateHintInput {
            left_input_revision: revisions[0],
            right_input_revision: revisions[1],
            same_vault: a.key.vault == b.key.vault,
            semantic: SemanticInput::Ready(&chunks),
            word_score: &words,
            lexical_overlap: left.lexical_overlap(right),
            literal_content_equal: false,
            preservation_cue: left.preservation_cue,
            left_targets: &left.primary_targets,
            right_targets: &right.primary_targets,
        },
        &config.update_hint(&profile.space, profile.calibration),
    )
    .ok()?;
    result.suggest().then_some(result)
}

pub(crate) fn segment_work(a: &Note, b: &Note, space: Option<&str>) -> usize {
    match (&a.vector, &b.vector) {
        (
            VectorEvidence::Current { space: x, segments: a, .. },
            VectorEvidence::Current { space: y, segments: b, .. },
        ) if Some(x.as_str()) == space && x == y => a.len().min(8) * b.len().min(8),
        _ => 0,
    }
}

fn association(
    left: &Note,
    right: &Note,
    corpus: &Corpus,
    policy: &Policy,
    incumbent: Option<&Facet>,
    segments: &mut crate::segments::SegmentCache,
) -> Option<(Option<Facet>, Option<StatementStrength>)> {
    let config = FrozenConfig::embedded();
    let revisions = [left.version, right.version];
    let words = match (&left.text, &right.text) {
        (Some(a), Some(b)) => {
            corpus.evidence((&left.key, a), (&right.key, b), revisions, policy.ordinary_rare_words)
        }
        _ => WordEvidenceBatch {
            left_input_revision: revisions[0],
            right_input_revision: revisions[1],
            corpus_epoch: 0,
            terms: Vec::new(),
            truncated: false,
        },
    };
    let calibration = policy.topic.as_ref().map(|p| (p.space.as_str(), p.calibration));
    let cfg = config.association(calibration);
    let semantic_score = calibration.and_then(|(space, _)| segments.score(left, right, space));
    let ready = semantic_score.as_ref().and_then(|s| s.as_ref().ok());
    let (semantic, health) = if let Some(ready) = ready {
        (SemanticInput::Ready(ready), if ready.sampled { "sampled" } else { "ready" })
    } else {
        let failure = semantic_score.as_ref().and_then(|s| s.as_ref().err());
        degraded(left, right, failure)
    };
    let word_only = ready.is_none();
    let context = [
        left.day.zip(right.day).map(|(a, b)| 1.0 / (1.0 + a.abs_diff(b) as f64)),
        overlap(&left.engineering, &right.engineering),
        overlap(&left.sources, &right.sources),
        overlap(&left.tags, &right.tags),
    ];
    let output = score::score_association(
        &AssociationInput {
            left_input_revision: revisions[0],
            right_input_revision: revisions[1],
            words: &words,
            semantic,
            context: ContextEvidence {
                writing_time: context[0],
                engineering_path: context[1],
                source_session: context[2],
                user_tag: context[3],
            },
            left_multiplier: 1.0,
            right_multiplier: 1.0,
            user_hidden: false,
            was_base_connected: incumbent.is_some_and(|f| f.word_only == word_only),
        },
        &cfg,
    )
    .ok()?;
    let inferred_change = calibration.and_then(|(space, profile)| {
        let a = left.text.as_ref()?;
        let b = right.text.as_ref()?;
        let (ad, bd) = (left.modified_day.or(left.day)?, right.modified_day.or(right.day)?);
        if ad == bd {
            return None;
        }
        let hint = score::score_update_hint(
            &score::UpdateHintInput {
                left_input_revision: revisions[0],
                right_input_revision: revisions[1],
                same_vault: left.key.vault == right.key.vault,
                semantic,
                word_score: &output.words,
                lexical_overlap: a.lexical_overlap(b),
                literal_content_equal: false,
                preservation_cue: if ad > bd { a.preservation_cue } else { b.preservation_cue },
                left_targets: &a.primary_targets,
                right_targets: &b.primary_targets,
            },
            &config.update_hint(space, profile),
        )
        .ok()?;
        hint.suggest().then_some((ad < bd, hint.rank_score))
    });
    if !output.connected() {
        return Some((None, inferred_change));
    }
    let (enter, exit) = if !word_only {
        let p = cfg.semantic_profile.as_ref()?;
        (p.threshold_on, p.threshold_off)
    } else {
        (cfg.word_only_threshold_on, cfg.word_only_threshold_off)
    };
    let terms = output
        .words
        .independent_terms
        .iter()
        .filter_map(|contribution| {
            let term = words.terms.iter().find(|t| t.canonical == contribution.canonical)?;
            Some(SharedWord {
                term: term.canonical.clone(),
                left: term.left.spans.iter().copied().take(8).map(evidence_span).collect(),
                right: term.right.spans.iter().copied().take(8).map(evidence_span).collect(),
            })
        })
        .collect();
    let facet = Facet {
        core: output.core_score as f32,
        weighted: output.association_score as f32,
        strength: output.display_strength as f32,
        context: context.map(|x| x.unwrap_or(0.0) as f32),
        terms,
        shared_strength: output.rare_word_score,
        similarity: output.semantic_affinity,
        coverage: ready.map(|x| [x.left_coverage, x.right_coverage]),
        best_segments: ready.and_then(|x| {
            Some(SegmentPair {
                left: evidence_span(x.best_pair.left_span?),
                right: evidence_span(x.best_pair.right_span?),
                cosine: x.best_pair.cosine,
            })
        }),
        sampled: ready.is_some_and(|x| x.sampled),
        health: health.into(),
        word_only,
        enter,
        exit,
        retained: incumbent.is_some_and(|f| f.word_only == word_only),
        inferred_change,
    };
    Some((Some(facet), inferred_change))
}

fn evidence_span(span: Utf8Span) -> EvidenceSpan {
    EvidenceSpan {
        title: span.field == score::TextField::Title,
        start: span.start as u32,
        end: span.end as u32,
    }
}

fn degraded(
    left: &Note,
    right: &Note,
    error: Option<&ScoreError>,
) -> (SemanticInput<'static>, &'static str) {
    let either = |test: fn(&VectorEvidence) -> bool| test(&left.vector) || test(&right.vector);
    if matches!(error, Some(ScoreError::SpaceMismatch | ScoreError::DimensionMismatch))
        || either(|x| matches!(x, VectorEvidence::Incompatible))
    {
        (SemanticInput::Failed, "incompatible")
    } else if either(|x| matches!(x, VectorEvidence::Stale)) {
        (SemanticInput::Pending, "stale")
    } else if error.is_some() || either(|x| matches!(x, VectorEvidence::Failed)) {
        (SemanticInput::Failed, "failed")
    } else if either(|x| matches!(x, VectorEvidence::Uncalibrated)) {
        (SemanticInput::Disabled, "uncalibrated")
    } else if either(|x| matches!(x, VectorEvidence::Pending)) {
        (SemanticInput::Pending, "pending")
    } else if either(|x| matches!(x, VectorEvidence::Missing)) {
        (SemanticInput::Missing, "missing")
    } else {
        (SemanticInput::Disabled, "disabled")
    }
}

pub(crate) fn cosine(a: &Note, b: &Note, expected: &str) -> Option<f32> {
    match (&a.vector, &b.vector) {
        (
            VectorEvidence::Current { space: sa, unit: va, .. },
            VectorEvidence::Current { space: sb, unit: vb, .. },
        ) if sa == expected && sa == sb => {
            aura_memory_association_core::clustering::cosine(va, vb).map(|x| x as f32)
        }
        _ => None,
    }
}

fn overlap(left: &BTreeSet<String>, right: &BTreeSet<String>) -> Option<f64> {
    if left.is_empty() || right.is_empty() {
        return None;
    }
    let common = left.intersection(right).count();
    Some(common as f64 / (left.len() + right.len() - common) as f64)
}
