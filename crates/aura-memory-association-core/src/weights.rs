//! A6: feed-forward, bounded weights. Archive changes do not advance evaluation_day.
//! Graph evidence must come from the content-only reference graph, never the
//! archive/weight-adjusted output graph. All persistent input is caller-owned.

use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceState {
    Active,
    Archived,
    Unknown,
}

#[derive(Clone, Copy, Debug)]
pub struct SourceArchive {
    pub session_id: u64,
    pub state: SourceState,
}

#[derive(Clone, Copy, Debug)]
pub struct RecallEvent {
    pub day: i64,
    pub direct: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NewerEvidence {
    None,
    Inferred { strength: f64 },
    ExplicitChange,
}

#[derive(Clone, Debug)]
pub struct WeightInput<'a> {
    pub evaluation_day: i64,
    pub created_day: Option<i64>,
    pub content_modified_day: Option<i64>,
    pub reference_degree: usize,
    pub reference_mean_strength: f64,
    pub recall_events: &'a [RecallEvent],
    pub sources: &'a [SourceArchive],
    pub newer: NewerEvidence,
    pub historical_query: bool,
    pub eligible: bool,
    pub always_include: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct WeightConfig {
    pub archive_floor: f64,
    pub recall_floor: f64,
    pub explicit_old_factor: f64,
    pub inferred_old_max_discount: f64,
    pub age_half_life_days: f64,
    pub use_half_life_days: f64,
    pub usage_cap_days: usize,
}

impl Default for WeightConfig {
    fn default() -> Self {
        Self {
            archive_floor: 0.35,
            recall_floor: 0.15,
            explicit_old_factor: 0.40,
            inferred_old_max_discount: 0.15,
            age_half_life_days: 180.0,
            use_half_life_days: 30.0,
            usage_cap_days: 8,
        }
    }
}

#[derive(Clone, Debug)]
pub struct WeightOutput {
    pub intrinsic: f64,
    pub archive_factor: f64,
    pub revision_factor: f64,
    pub recall_weight: f64,
    pub display_weight: f64,
    pub association_factor: f64,
    /// For the base graph/hysteresis; combine with archive_project exactly once.
    pub unarchived_association_factor: f64,
    pub graph_bonus: f64,
    pub recency_bonus: f64,
    pub usage_bonus: f64,
    pub unique_sources: usize,
    pub archived_sources: usize,
    pub unknown_sources: usize,
    pub effective_recall_days: usize,
    pub eligible: bool,
    pub always_include: bool,
}

pub fn calculate(input: &WeightInput<'_>, cfg: WeightConfig) -> Result<WeightOutput, &'static str> {
    // The adapter should supply bounded, deduplicated summaries, not lifetime
    // logs. Oversized inputs request another summarized work item explicitly.
    if input.sources.len() > 4096 || input.recall_events.len() > 4096 {
        return Err("weight input budget exceeded; aggregate source/recall snapshot first");
    }
    for x in [
        cfg.archive_floor,
        cfg.recall_floor,
        cfg.explicit_old_factor,
        cfg.inferred_old_max_discount,
    ] {
        if !x.is_finite() || !(0.0..=1.0).contains(&x) {
            return Err("invalid bounded configuration");
        }
    }
    if cfg.age_half_life_days <= 0.0
        || !cfg.age_half_life_days.is_finite()
        || cfg.use_half_life_days <= 0.0
        || !cfg.use_half_life_days.is_finite()
        || cfg.usage_cap_days == 0
    {
        return Err("invalid decay configuration");
    }
    if !input.reference_mean_strength.is_finite() {
        return Err("invalid reference strength");
    }
    let mut sources = BTreeMap::new();
    for s in input.sources {
        if let Some(previous) = sources.insert(s.session_id, s.state)
            && previous != s.state
        {
            return Err("inconsistent source snapshot");
        }
    }
    let archived = sources.values().filter(|s| **s == SourceState::Archived).count();
    let unknown = sources.values().filter(|s| **s == SourceState::Unknown).count();
    let archive = if sources.is_empty() {
        1.0
    } else {
        1.0 - (1.0 - cfg.archive_floor) * archived as f64 / sources.len() as f64
    };
    let degree_signal = ((1.0 + input.reference_degree as f64).ln() / 65.0_f64.ln()).min(1.0);
    let graph_bonus = 0.12 * degree_signal * input.reference_mean_strength.clamp(0.0, 1.0);
    let content_day = input.content_modified_day.or(input.created_day);
    let recency_bonus = content_day.map_or(0.075, |day| {
        let age = input.evaluation_day.saturating_sub(day).max(0) as f64;
        0.15 * (-std::f64::consts::LN_2 * age / cfg.age_half_life_days).exp()
    });
    // Graph-expanded appearances never count as reinforcement. At most one
    // direct recall per calendar day, with a fixed cap on the newest days.
    let days: BTreeSet<_> = input
        .recall_events
        .iter()
        .filter(|e| e.direct && e.day <= input.evaluation_day)
        .map(|e| e.day)
        .collect();
    let selected: Vec<_> = days.iter().rev().take(cfg.usage_cap_days).copied().collect();
    let use_mass: f64 = selected
        .iter()
        .map(|day| {
            let age = input.evaluation_day.saturating_sub(*day) as f64;
            (-std::f64::consts::LN_2 * age / cfg.use_half_life_days).exp()
        })
        .sum();
    let usage_bonus = 0.08 * (use_mass / cfg.usage_cap_days as f64).min(1.0);
    let intrinsic = (0.50 + graph_bonus + recency_bonus + usage_bonus).clamp(0.50, 0.85);
    let revision = if input.historical_query {
        1.0
    } else {
        match input.newer {
            NewerEvidence::None => 1.0,
            NewerEvidence::ExplicitChange => cfg.explicit_old_factor,
            NewerEvidence::Inferred { strength } => {
                if !strength.is_finite() {
                    return Err("invalid newer evidence");
                }
                1.0 - cfg.inferred_old_max_discount * strength.clamp(0.0, 1.0)
            }
        }
    };
    let recall = if input.eligible {
        (intrinsic * archive * revision).clamp(cfg.recall_floor, 1.0)
    } else {
        0.0
    };
    // Statement aging affects retrieval/display; it does not erase the very
    // old/new content association used to explain the change.
    let unarchived_assoc = if input.eligible { 0.90 + 0.10 * intrinsic } else { 0.0 };
    let assoc = unarchived_assoc * archive;
    Ok(WeightOutput {
        intrinsic,
        archive_factor: archive,
        revision_factor: revision,
        recall_weight: recall,
        display_weight: recall,
        association_factor: assoc,
        unarchived_association_factor: unarchived_assoc,
        graph_bonus,
        recency_bonus,
        usage_bonus,
        unique_sources: sources.len(),
        archived_sources: archived,
        unknown_sources: unknown,
        effective_recall_days: selected.len(),
        eligible: input.eligible,
        always_include: input.always_include && input.eligible,
    })
}

pub fn pair_multiplier(a: &WeightOutput, b: &WeightOutput) -> f64 {
    (a.association_factor * b.association_factor).sqrt()
}

/// Preserve the unarchived base hysteresis state/offers. Archive is a reversible
/// projection, not a deletion followed by re-admission using tau_on.
/// `base_accepted` MUST already include normal A3 admission with the
/// unarchived_association_factor. `base_weighted_score` excludes archive;
/// passing association_factor here and multiplying archive again is invalid.
pub fn archive_project(
    base_accepted: bool,
    base_weighted_score: f64,
    a_archive: f64,
    b_archive: f64,
    tau_off: f64,
) -> Result<(bool, f64), &'static str> {
    if [base_weighted_score, a_archive, b_archive, tau_off]
        .iter()
        .any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))
    {
        return Err("invalid archive projection");
    }
    let effective = base_weighted_score * (a_archive * b_archive).sqrt();
    Ok((base_accepted && effective >= tau_off, effective))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn inp<'a>(sources: &'a [SourceArchive], events: &'a [RecallEvent]) -> WeightInput<'a> {
        WeightInput {
            evaluation_day: 100,
            created_day: Some(20),
            content_modified_day: Some(80),
            reference_degree: 6,
            reference_mean_strength: 0.8,
            recall_events: events,
            sources,
            newer: NewerEvidence::None,
            historical_query: false,
            eligible: true,
            always_include: false,
        }
    }
    #[test]
    fn archive_roundtrip_is_exact_with_same_nonarchive_inputs() {
        let active = [SourceArchive { session_id: 1, state: SourceState::Active }];
        let archived = [SourceArchive { session_id: 1, state: SourceState::Archived }];
        let a = calculate(&inp(&active, &[]), WeightConfig::default()).expect("fixture result");
        let b = calculate(&inp(&archived, &[]), WeightConfig::default()).expect("fixture result");
        let c = calculate(&inp(&active, &[]), WeightConfig::default()).expect("fixture result");
        assert!(b.recall_weight < a.recall_weight);
        assert_eq!(a.recall_weight.to_bits(), c.recall_weight.to_bits());
        assert_eq!(a.association_factor.to_bits(), c.association_factor.to_bits());
    }
    #[test]
    fn archive_projection_restores_preexisting_hysteresis_edge() {
        // .76 is between .74 exit and .78 entry. Re-entering from scratch loses it.
        assert!(archive_project(true, 0.76, 1., 1., 0.74).expect("fixture result").0);
        assert!(!archive_project(true, 0.76, 0.35, 1., 0.74).expect("fixture result").0);
        assert!(archive_project(true, 0.76, 1., 1., 0.74).expect("fixture result").0);
    }
    #[test]
    fn duplicate_sources_do_not_change_archive_fraction() {
        let s = [
            SourceArchive { session_id: 1, state: SourceState::Archived },
            SourceArchive { session_id: 2, state: SourceState::Active },
        ];
        let mut d = s.to_vec();
        d.push(s[0]);
        assert_eq!(
            calculate(&inp(&s, &[]), WeightConfig::default())
                .expect("fixture result")
                .archive_factor,
            calculate(&inp(&d, &[]), WeightConfig::default())
                .expect("fixture result")
                .archive_factor
        );
    }
    #[test]
    fn recall_loop_capped_and_expansion_not_rewarded() {
        let events: Vec<_> = (0..4096).map(|_| RecallEvent { day: 99, direct: true }).collect();
        let a = calculate(&inp(&[], &events), WeightConfig::default()).expect("fixture result");
        let b =
            calculate(&inp(&[], &[RecallEvent { day: 99, direct: true }]), WeightConfig::default())
                .expect("fixture result");
        assert_eq!(a.usage_bonus, b.usage_bonus);
        let e = calculate(
            &inp(&[], &[RecallEvent { day: 99, direct: false }]),
            WeightConfig::default(),
        )
        .expect("fixture result");
        assert_eq!(e.usage_bonus, 0.0);
        assert!(a.usage_bonus <= 0.08);
    }
    #[test]
    fn inferred_newer_is_weaker_than_explicit_and_history_restores() {
        let mut x = inp(&[], &[]);
        x.newer = NewerEvidence::Inferred { strength: 1. };
        let a = calculate(&x, WeightConfig::default()).expect("fixture result");
        x.newer = NewerEvidence::ExplicitChange;
        let b = calculate(&x, WeightConfig::default()).expect("fixture result");
        assert!(a.recall_weight > b.recall_weight);
        assert_eq!(a.association_factor, b.association_factor);
        x.historical_query = true;
        let c = calculate(&x, WeightConfig::default()).expect("fixture result");
        assert_eq!(c.revision_factor, 1.);
    }
    #[test]
    fn ineligible_pinned_is_not_recalled() {
        let mut x = inp(&[], &[]);
        x.eligible = false;
        x.always_include = true;
        let w = calculate(&x, WeightConfig::default()).expect("fixture result");
        assert_eq!(w.recall_weight, 0.);
        assert!(!w.always_include);
    }
}
