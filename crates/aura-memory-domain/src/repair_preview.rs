use crate::{MemoryInvalidFile, MemoryRepairChange, MemoryRepairPreview};
use aura_domain_common::WorkspacePath;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryDesktopRepairChange {
    pub path: WorkspacePath,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub expected_hash: Option<String>,
    pub proposed_hash: String,
    pub changes: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryDesktopRepairPreview {
    pub preview_token: String,
    pub changes: Vec<MemoryDesktopRepairChange>,
    pub manual: Vec<MemoryInvalidFile>,
    pub rebuild_index: bool,
}

impl From<MemoryDesktopRepairPreview> for MemoryRepairPreview {
    fn from(preview: MemoryDesktopRepairPreview) -> Self {
        Self {
            preview_token: preview.preview_token,
            changes: preview
                .changes
                .into_iter()
                .map(|change| MemoryRepairChange {
                    path: change.path,
                    expected_hash: change.expected_hash,
                    proposed_hash: change.proposed_hash,
                    changes: change.changes,
                })
                .collect(),
            manual: preview.manual,
            rebuild_index: preview.rebuild_index,
        }
    }
}
