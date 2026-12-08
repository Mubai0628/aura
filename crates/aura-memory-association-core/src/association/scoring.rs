use super::*;

#[derive(Debug, Clone, Copy)]
pub enum SemanticInput<'a> {
    Disabled,
    Missing,
    Pending,
    Failed,
    Ready(&'a MultiChunkScore),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SemanticHealth {
    Ready,
    Sampled,
    Disabled,
    Missing,
    Pending,
    Failed,
    Stale,
    Incompatible,
}

#[derive(Debug, Clone, Default)]
pub struct ContextEvidence {
    pub writing_time: Option<f64>,
    pub engineering_path: Option<f64>,
    pub source_session: Option<f64>,
    /// Automatic clustering tags MUST NOT enter this value.
    pub user_tag: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct SemanticProfile {
    pub space_id: String,
    pub aggregation_fingerprint: u64,
    pub threshold_on: f64,
    pub threshold_off: f64,
    pub allow_sampled_provisional: bool,
}

#[derive(Debug, Clone)]
pub struct AssociationConfig {
    pub words: WordConfig,
    pub semantic_profile: Option<SemanticProfile>,
    pub word_only_threshold_on: f64,
    pub word_only_threshold_off: f64,
    pub context_gain: f64,
}

impl AssociationConfig {
    pub fn experimental(space_id: impl Into<String>, chunk_config: &MultiChunkConfig) -> Self {
        Self {
            words: WordConfig::default(),
            semantic_profile: Some(SemanticProfile {
                space_id: space_id.into(),
                aggregation_fingerprint: chunk_config.fingerprint(),
                threshold_on: 0.82,
                threshold_off: 0.78,
                allow_sampled_provisional: true,
            }),
            word_only_threshold_on: 0.86,
            word_only_threshold_off: 0.82,
            context_gain: 0.12,
        }
    }
    pub fn word_only() -> Self {
        let mut out = Self::experimental("disabled", &MultiChunkConfig::default());
        out.semantic_profile = None;
        out
    }
    pub fn fingerprint(&self) -> u64 {
        let mut h = Hash64::new();
        h.bytes(b"association-noisy-or-v1");
        h.u64(ALGORITHM_VERSION as u64);
        h.usize(self.words.max_terms_visited);
        h.usize(self.words.max_independent_terms);
        h.usize(self.words.max_spans_per_side);
        h.f64(self.words.minimum_surface_score);
        h.f64(self.words.rarity_floor_multiplier);
        h.f64(self.word_only_threshold_on);
        h.f64(self.word_only_threshold_off);
        h.f64(self.context_gain);
        match &self.semantic_profile {
            Some(p) => {
                h.u64(1);
                h.bytes(p.space_id.as_bytes());
                h.u64(p.aggregation_fingerprint);
                h.f64(p.threshold_on);
                h.f64(p.threshold_off);
                h.u64(p.allow_sampled_provisional as u64);
            }
            None => h.u64(0),
        }
        h.finish()
    }
}

#[derive(Debug, Clone)]
pub struct AssociationInput<'a> {
    pub left_input_revision: u64,
    pub right_input_revision: u64,
    pub words: &'a WordEvidenceBatch,
    pub semantic: SemanticInput<'a>,
    pub context: ContextEvidence,
    /// A6 outputs an association multiplier in [0,1], baseline 1. Do not pass
    /// the raw importance field (whose neutral value may be 0.5).
    pub left_multiplier: f64,
    pub right_multiplier: f64,
    /// Persistent user correction, checked before calculating any evidence.
    pub user_hidden: bool,
    /// Raw G0 acceptance/retention state, NEVER the archived projection state.
    /// The adapter must match (profile_fingerprint, word_only_profile) and the
    /// current content generation before passing true. A fallback profile may
    /// not inherit a different model/profile's hysteresis retention threshold.
    pub was_base_connected: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssociationDecision {
    Connected,
    ProvisionalConnected,
    Rejected,
    SuppressedByWeight,
    Hidden,
}

#[derive(Debug, Clone)]
pub struct AssociationScore {
    pub decision: AssociationDecision,
    pub base_accepted: bool,
    pub core_score: f64,
    pub semantic_affinity: Option<f64>,
    pub rare_word_score: f64,
    pub association_multiplier: f64,
    pub association_score: f64,
    pub display_strength: f64,
    pub threshold: f64,
    pub context_support: f64,
    pub context_coverage: f64,
    pub semantic_health: SemanticHealth,
    pub word_only_profile: bool,
    pub partial: bool,
    pub words: WordScore,
    pub profile_fingerprint: u64,
}

impl AssociationScore {
    pub fn connected(&self) -> bool {
        matches!(
            self.decision,
            AssociationDecision::Connected | AssociationDecision::ProvisionalConnected
        )
    }
}

pub fn score_association(
    input: &AssociationInput<'_>,
    config: &AssociationConfig,
) -> Result<AssociationScore, ScoreError> {
    let empty_words = || WordScore {
        left_input_revision: input.left_input_revision,
        right_input_revision: input.right_input_revision,
        corpus_epoch: input.words.corpus_epoch,
        strength: 0.0,
        independent_terms: Vec::new(),
        common_terms: Vec::new(),
        visited_terms: 0,
        omitted_correlated_terms: 0,
        truncated: false,
        small_corpus: false,
    };
    if input.user_hidden {
        return Ok(AssociationScore {
            decision: AssociationDecision::Hidden,
            base_accepted: false,
            core_score: 0.0,
            semantic_affinity: None,
            rare_word_score: 0.0,
            association_multiplier: 0.0,
            association_score: 0.0,
            display_strength: 0.0,
            threshold: 0.0,
            context_support: 0.0,
            context_coverage: 0.0,
            semantic_health: SemanticHealth::Disabled,
            word_only_profile: false,
            partial: false,
            words: empty_words(),
            profile_fingerprint: config.fingerprint(),
        });
    }
    if !valid_thresholds(config.word_only_threshold_on, config.word_only_threshold_off)
        || !unit(config.context_gain)
        || config.context_gain > 0.15
    {
        return Err(ScoreError::InvalidConfig);
    }
    if let Some(p) = &config.semantic_profile
        && (p.space_id.is_empty() || !valid_thresholds(p.threshold_on, p.threshold_off))
    {
        return Err(ScoreError::InvalidConfig);
    }
    if input.words.left_input_revision != input.left_input_revision
        || input.words.right_input_revision != input.right_input_revision
    {
        return Err(ScoreError::StaleInput);
    }
    if !unit(input.left_multiplier) || !unit(input.right_multiplier) {
        return Err(ScoreError::InvalidWeight);
    }
    let words = score_shared_words(input.words, &config.words)?;
    let (semantic, health) = semantic_value(
        input.semantic,
        input.left_input_revision,
        input.right_input_revision,
        config.semantic_profile.as_ref(),
    );
    let word_only = semantic.is_none();
    let (on, off) = match (semantic, config.semantic_profile.as_ref()) {
        (Some(_), Some(p)) => (p.threshold_on, p.threshold_off),
        _ => (config.word_only_threshold_on, config.word_only_threshold_off),
    };
    let threshold = if input.was_base_connected { off } else { on };
    let s = semantic.unwrap_or(0.0);
    let r = words.strength;
    // Common words have r=0 exactly. Strong rare words can cross the gate even
    // when s is low. No structured-LLM identity or technical-shape bypass.
    let core = 1.0 - (1.0 - s) * (1.0 - r);
    let base_accepted = core >= threshold;
    let multiplier = (input.left_multiplier * input.right_multiplier).sqrt();
    let weighted = core * multiplier;
    let (context, coverage) = context_score(&input.context)?;
    let display = weighted + (1.0 - weighted) * config.context_gain * context;
    let partial = words.truncated
        || matches!(
            health,
            SemanticHealth::Sampled
                | SemanticHealth::Pending
                | SemanticHealth::Failed
                | SemanticHealth::Stale
                | SemanticHealth::Incompatible
        );
    let decision = if !base_accepted {
        AssociationDecision::Rejected
    } else if weighted < threshold {
        AssociationDecision::SuppressedByWeight
    } else if partial {
        AssociationDecision::ProvisionalConnected
    } else {
        AssociationDecision::Connected
    };
    Ok(AssociationScore {
        decision,
        base_accepted,
        core_score: core,
        semantic_affinity: semantic,
        rare_word_score: r,
        association_multiplier: multiplier,
        association_score: weighted,
        display_strength: display,
        threshold,
        context_support: context,
        context_coverage: coverage,
        semantic_health: health,
        word_only_profile: word_only,
        partial,
        words,
        profile_fingerprint: config.fingerprint(),
    })
}

pub(super) fn semantic_value(
    input: SemanticInput<'_>,
    left_revision: u64,
    right_revision: u64,
    profile: Option<&SemanticProfile>,
) -> (Option<f64>, SemanticHealth) {
    let Some(p) = profile else {
        return (None, SemanticHealth::Disabled);
    };
    match input {
        SemanticInput::Disabled => (None, SemanticHealth::Disabled),
        SemanticInput::Missing => (None, SemanticHealth::Missing),
        SemanticInput::Pending => (None, SemanticHealth::Pending),
        SemanticInput::Failed => (None, SemanticHealth::Failed),
        SemanticInput::Ready(s) => {
            if s.left_input_revision != left_revision || s.right_input_revision != right_revision {
                return (None, SemanticHealth::Stale);
            }
            if s.space_id != p.space_id || s.aggregation_fingerprint != p.aggregation_fingerprint {
                return (None, SemanticHealth::Incompatible);
            }
            if !unit(s.affinity) {
                return (None, SemanticHealth::Failed);
            }
            if s.sampled && !p.allow_sampled_provisional {
                return (None, SemanticHealth::Sampled);
            }
            (
                Some(s.affinity),
                if s.sampled { SemanticHealth::Sampled } else { SemanticHealth::Ready },
            )
        }
    }
}

fn context_score(c: &ContextEvidence) -> Result<(f64, f64), ScoreError> {
    let values = [
        (c.writing_time, 0.15),
        (c.engineering_path, 0.35),
        (c.source_session, 0.20),
        (c.user_tag, 0.30),
    ];
    let mut sum = 0.0;
    let mut coverage = 0.0;
    for (value, weight) in values {
        if let Some(x) = value {
            if !unit(x) {
                return Err(ScoreError::InvalidContext);
            }
            sum += weight * x;
            coverage += weight;
        }
    }
    Ok((sum, coverage))
}
