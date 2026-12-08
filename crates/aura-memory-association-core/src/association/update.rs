use super::scoring::semantic_value;
use super::*;
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TargetKind {
    ConfigurationKey,
    QualifiedSymbol,
    FilePath,
    Ticket,
    Url,
    Email,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct TypedTarget {
    pub kind: TargetKind,
    /// Must be supplied by a deterministic qualified-source rule, not guessed.
    pub namespace: String,
    pub value: String,
    /// True only for the item being configured/described, not incidental mentions.
    pub primary: bool,
}

#[derive(Debug, Clone)]
pub struct UpdateHintConfig {
    pub semantic_profile: SemanticProfile,
    pub minimum_bidirectional_coverage: f64,
    pub minimum_lexical_overlap: f64,
    pub minimum_rare_anchor: f64,
    pub max_targets: usize,
}

impl UpdateHintConfig {
    pub fn experimental(space_id: impl Into<String>, chunks: &MultiChunkConfig) -> Self {
        Self {
            semantic_profile: SemanticProfile {
                space_id: space_id.into(),
                aggregation_fingerprint: chunks.fingerprint(),
                threshold_on: 0.90,
                threshold_off: 0.90,
                allow_sampled_provisional: false,
            },
            minimum_bidirectional_coverage: 0.80,
            minimum_lexical_overlap: 0.65,
            minimum_rare_anchor: 0.60,
            max_targets: 16,
        }
    }
    pub fn fingerprint(&self) -> u64 {
        let mut h = Hash64::new();
        h.bytes(b"update-hint-rank-only-v2-preservation");
        h.u64(ALGORITHM_VERSION as u64);
        h.bytes(self.semantic_profile.space_id.as_bytes());
        h.u64(self.semantic_profile.aggregation_fingerprint);
        h.f64(self.semantic_profile.threshold_on);
        h.u64(self.semantic_profile.allow_sampled_provisional as u64);
        h.f64(self.minimum_bidirectional_coverage);
        h.f64(self.minimum_lexical_overlap);
        h.f64(self.minimum_rare_anchor);
        h.usize(self.max_targets);
        h.finish()
    }
}

#[derive(Debug, Clone)]
pub struct UpdateHintInput<'a> {
    pub left_input_revision: u64,
    pub right_input_revision: u64,
    pub same_vault: bool,
    pub semantic: SemanticInput<'a>,
    pub word_score: &'a WordScore,
    /// Deterministic content-token overlap from the adapter, excluding manual
    /// wikilink lines, generic tokens, and automatic clustering tags.
    pub lexical_overlap: f64,
    /// Equality of nonempty canonical content, verified by the adapter.
    pub literal_content_equal: bool,
    /// Literal cue in the newer text that another rule remains in force.
    /// Suppresses an update hint, never the ordinary A3 association.
    pub preservation_cue: bool,
    pub left_targets: &'a [TypedTarget],
    pub right_targets: &'a [TypedTarget],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateHintDecision {
    SuggestReview,
    LiteralDuplicateReview,
    BelowThreshold,
    Insufficient,
    TypedTargetMismatch,
    CrossVault,
    TruncatedTargets,
    PreservationCue,
}

/// Versioned conservative string rules, not a contradiction classifier.
pub fn has_preservation_cue(text: &str) -> bool {
    let text = text.to_lowercase();
    [
        "不改变",
        "不影响",
        "保持不变",
        "不作调整",
        "仍然适用",
        "依旧适用",
        "does not change",
        "do not change",
        "does not affect",
        "remain unchanged",
        "remains unchanged",
        "still apply",
        "still applies",
        "continue to apply",
    ]
    .iter()
    .any(|cue| text.contains(cue))
}

#[derive(Debug, Clone)]
pub struct UpdateHintScore {
    pub decision: UpdateHintDecision,
    pub rank_score: f64,
    pub semantic_affinity: Option<f64>,
    pub semantic_health: SemanticHealth,
    pub typed_anchor: bool,
    pub mismatched_kind: Option<TargetKind>,
    pub best_pair: Option<BestChunkPair>,
    pub profile_fingerprint: u64,
}

impl UpdateHintScore {
    pub fn suggest(&self) -> bool {
        matches!(
            self.decision,
            UpdateHintDecision::SuggestReview | UpdateHintDecision::LiteralDuplicateReview
        )
    }
}

/// A10 returns a ranked *review hint*. No branch authorizes an overwrite,
/// automatic merge, old-note demotion, or a claim of contradiction/supersession.
pub fn score_update_hint(
    input: &UpdateHintInput<'_>,
    config: &UpdateHintConfig,
) -> Result<UpdateHintScore, ScoreError> {
    if !unit(config.semantic_profile.threshold_on)
        || !unit(config.minimum_bidirectional_coverage)
        || !unit(config.minimum_lexical_overlap)
        || !unit(config.minimum_rare_anchor)
        || config.max_targets == 0
        || config.max_targets > MAX_TARGET_INPUTS
        || !unit(input.lexical_overlap)
        || !unit(input.word_score.strength)
    {
        return Err(ScoreError::InvalidConfig);
    }
    if input.word_score.left_input_revision != input.left_input_revision
        || input.word_score.right_input_revision != input.right_input_revision
    {
        return Err(ScoreError::StaleInput);
    }
    let (semantic, health) = semantic_value(
        input.semantic,
        input.left_input_revision,
        input.right_input_revision,
        Some(&config.semantic_profile),
    );
    let mut result = UpdateHintScore {
        decision: UpdateHintDecision::Insufficient,
        rank_score: 0.0,
        semantic_affinity: semantic,
        semantic_health: health,
        typed_anchor: false,
        mismatched_kind: None,
        best_pair: None,
        profile_fingerprint: config.fingerprint(),
    };
    if !input.same_vault {
        result.decision = UpdateHintDecision::CrossVault;
        return Ok(result);
    }
    if input.left_targets.len() > config.max_targets
        || input.right_targets.len() > config.max_targets
        || input
            .left_targets
            .iter()
            .chain(input.right_targets)
            .any(|t| t.namespace.len() > 1024 || t.value.len() > 1024)
    {
        result.decision = UpdateHintDecision::TruncatedTargets;
        return Ok(result);
    }
    // Complete bounded primary target sets: a known different config key cannot
    // be overridden by nearly identical prose or a high embedding cosine.
    for kind in [
        TargetKind::ConfigurationKey,
        TargetKind::QualifiedSymbol,
        TargetKind::FilePath,
        TargetKind::Ticket,
        TargetKind::Url,
        TargetKind::Email,
    ] {
        let keys = |targets: &[TypedTarget]| -> BTreeSet<(String, String)> {
            targets
                .iter()
                .filter(|t| {
                    t.primary && t.kind == kind && !t.namespace.is_empty() && !t.value.is_empty()
                })
                .map(|t| (t.namespace.clone(), t.value.clone()))
                .collect()
        };
        let a = keys(input.left_targets);
        let b = keys(input.right_targets);
        if !a.is_empty() && !b.is_empty() {
            if a.is_disjoint(&b) {
                result.decision = UpdateHintDecision::TypedTargetMismatch;
                result.mismatched_kind = Some(kind);
                return Ok(result);
            }
            if a == b {
                result.typed_anchor = true;
            }
        }
    }
    if input.literal_content_equal {
        result.decision = UpdateHintDecision::LiteralDuplicateReview;
        result.rank_score = 1.0;
        return Ok(result);
    }
    if input.preservation_cue {
        result.decision = UpdateHintDecision::PreservationCue;
        return Ok(result);
    }
    let Some(s) = semantic else {
        return Ok(result);
    };
    let SemanticInput::Ready(chunks) = input.semantic else {
        return Ok(result);
    };
    result.best_pair = Some(chunks.best_pair.clone());
    let coverage = chunks.left_coverage.min(chunks.right_coverage);
    if !unit(coverage) {
        return Err(ScoreError::InvalidVector);
    }
    let anchored = result.typed_anchor
        || input.word_score.strength >= config.minimum_rare_anchor
        || input.lexical_overlap >= config.minimum_lexical_overlap;
    result.rank_score = s * coverage;
    if s >= config.semantic_profile.threshold_on
        && coverage >= config.minimum_bidirectional_coverage
        && anchored
        && !input.word_score.truncated
    {
        result.decision = UpdateHintDecision::SuggestReview;
    } else {
        result.decision = UpdateHintDecision::BelowThreshold;
    }
    Ok(result)
}
