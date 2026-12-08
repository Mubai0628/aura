use crate::{
    association::{
        AssociationConfig, MultiChunkConfig, SemanticProfile, UpdateHintConfig, WordConfig,
    },
    retrieval::RetrievalConfig,
    text::RarityConfig,
    weights::WeightConfig,
};
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

/// Thresholds established with the product's encoder and its exact space identifier.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Calibration {
    pub association_on: f64,
    pub association_off: f64,
    pub update_on: f64,
    pub cluster_join: f64,
}

impl Calibration {
    pub fn valid(self) -> bool {
        [self.association_on, self.association_off, self.update_on, self.cluster_join]
            .iter()
            .all(|x| (0.0..=1.0).contains(x))
            && self.association_off < self.association_on
    }
}

/// Shared policy parameters, separate from thresholds measured for a particular encoder.
#[derive(Debug, Deserialize)]
pub struct FrozenConfig {
    pub version: u32,
    pub rare_minimum: f64,
    pub word_only_on: f64,
    pub word_only_off: f64,
    pub chunk_top_two_weight: f64,
    pub update_coverage: f64,
    pub update_lexical: f64,
    pub cluster_min_members: usize,
    pub topic_max_chunks: usize,
    pub recall_weight_strength: f64,
    pub recall_query_min: f64,
    pub recall_graph_bonus: f64,
}

impl FrozenConfig {
    pub fn embedded() -> &'static Self {
        static RELEASE: OnceLock<FrozenConfig> = OnceLock::new();
        RELEASE.get_or_init(|| {
            serde_json::from_str(include_str!("../resources/native-v2.json"))
                .expect("bundled native association parameters")
        })
    }

    pub fn chunks(&self) -> MultiChunkConfig {
        MultiChunkConfig {
            max_chunks_per_side: 8,
            max_dimensions: crate::association::MAX_DIMENSIONS,
            chunk_mass_cap: 128,
            top_two_weight: self.chunk_top_two_weight,
        }
    }

    pub fn association(&self, calibration: Option<(&str, Calibration)>) -> AssociationConfig {
        AssociationConfig {
            words: WordConfig {
                max_terms_visited: 128,
                max_independent_terms: 4,
                max_spans_per_side: 8,
                minimum_surface_score: 0.60,
                rarity_floor_multiplier: 0.8,
            },
            semantic_profile: calibration.map(|(space, profile)| {
                self.semantic(space, profile.association_on, profile.association_off)
            }),
            word_only_threshold_on: self.word_only_on,
            word_only_threshold_off: self.word_only_off,
            context_gain: 0.12,
        }
    }

    fn semantic(&self, space: &str, enter: f64, exit: f64) -> SemanticProfile {
        SemanticProfile {
            space_id: space.to_owned(),
            aggregation_fingerprint: self.chunks().fingerprint(),
            threshold_on: enter,
            threshold_off: exit,
            allow_sampled_provisional: true,
        }
    }

    pub fn update_hint(&self, space: &str, calibration: Calibration) -> UpdateHintConfig {
        let mut semantic_profile =
            self.semantic(space, calibration.update_on, calibration.update_on);
        semantic_profile.allow_sampled_provisional = false;
        UpdateHintConfig {
            semantic_profile,
            minimum_bidirectional_coverage: self.update_coverage,
            minimum_lexical_overlap: self.update_lexical,
            minimum_rare_anchor: 0.60,
            max_targets: 16,
        }
    }

    pub fn rarity(&self) -> RarityConfig {
        RarityConfig { minimum_score: self.rare_minimum, maximum_mentions: 128 }
    }

    pub fn weights(&self) -> WeightConfig {
        WeightConfig {
            archive_floor: 0.35,
            recall_floor: 0.15,
            explicit_old_factor: 0.40,
            inferred_old_max_discount: 0.15,
            age_half_life_days: 180.0,
            use_half_life_days: 30.0,
            usage_cap_days: 8,
        }
    }

    pub fn retrieval(
        &self,
        minimum_association: f64,
        weighted: bool,
        expand: bool,
    ) -> RetrievalConfig {
        RetrievalConfig {
            keep: 3,
            protect_direct: 2,
            max_related: usize::from(expand),
            min_association: minimum_association,
            min_query_relevance: self.recall_query_min,
            graph_bonus: self.recall_graph_bonus,
            weight_strength: if weighted { self.recall_weight_strength } else { 0.0 },
        }
    }
}
