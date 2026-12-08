use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SimilarMemoryPolicy {
    #[default]
    BlockCreate,
    AnnotateWrite,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CrossVaultLinkOwner {
    #[default]
    Project,
    Global,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct NativeAssociationSettings {
    pub ordinary_rare_words: bool,
    pub auto_tags: bool,
    pub associated_recall: bool,
    pub search_related: bool,
    #[schemars(range(max = 128))]
    pub search_related_per_result: u8,
    #[schemars(range(max = 128))]
    pub search_related_total: u8,
    pub weighted_recall: bool,
    pub similar_memory_policy: SimilarMemoryPolicy,
    pub cross_vault_link_owner: CrossVaultLinkOwner,
}

impl Default for NativeAssociationSettings {
    fn default() -> Self {
        Self {
            ordinary_rare_words: true,
            auto_tags: false,
            associated_recall: false,
            search_related: true,
            search_related_per_result: 2,
            search_related_total: 6,
            weighted_recall: false,
            similar_memory_policy: SimilarMemoryPolicy::BlockCreate,
            cross_vault_link_owner: CrossVaultLinkOwner::Project,
        }
    }
}

impl NativeAssociationSettings {
    pub(crate) fn validate(self) -> Result<(), crate::ConfigValidationError> {
        if self.search_related_per_result > 128 || self.search_related_total > 128 {
            return Err(crate::ConfigValidationError::Semantic(
                "Each memory search association limit must be at most 128.".into(),
            ));
        }
        Ok(())
    }
}
