mod controls;
pub use controls::*;
mod placement;
pub use placement::*;

use crate::{MemoryScope, MemoryStatus, VaultScope};
use aura_domain_common::{ArtifactId, MemoryId, Revision, UtcTimestamp, WorkspaceId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

fn deserialize_page_size<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<u32, D::Error> {
    let size = u32::deserialize(deserializer)?;
    if (1..=128).contains(&size) {
        Ok(size)
    } else {
        Err(serde::de::Error::custom("canvas page size must be between 1 and 128"))
    }
}

#[derive(
    Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize, JsonSchema,
)]
#[serde(transparent)]
pub struct GraphCounter(
    #[schemars(
        with = "String",
        regex(
            pattern = "^(?:0|[1-9][0-9]{0,18}|1[0-7][0-9]{18}|18[0-3][0-9]{17}|184[0-3][0-9]{16}|1844[0-5][0-9]{15}|18446[0-6][0-9]{14}|184467[0-3][0-9]{13}|1844674[0-3][0-9]{12}|184467440[0-6][0-9]{10}|1844674407[0-2][0-9]{9}|18446744073[0-6][0-9]{8}|1844674407370[0-8][0-9]{6}|18446744073709[0-4][0-9]{5}|184467440737095[0-4][0-9]{4}|18446744073709550[0-9]{3}|18446744073709551[0-5][0-9]{2}|1844674407370955160[0-9]{1}|1844674407370955161[0-4]|18446744073709551615)(?![\\s\\S])"
        )
    )]
    pub Revision,
);

impl GraphCounter {
    pub const fn new(value: u64) -> Self {
        Self(Revision::new(value))
    }
    pub const fn value(self) -> u64 {
        self.0.value()
    }
}

#[derive(
    Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize, JsonSchema,
)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum GraphNodeId {
    Global { memory_id: MemoryId },
    Project { workspace_id: WorkspaceId, memory_id: MemoryId },
    Workspace { workspace_id: WorkspaceId },
}

#[derive(
    Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum GraphFacet {
    Association,
    Related,
    Supersedes,
    Conflicts,
    Wikilink,
    ChangedStatement,
}

#[derive(
    Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize, JsonSchema,
)]
#[serde(deny_unknown_fields)]
pub struct GraphLinkId {
    pub a: GraphNodeId,
    pub b: GraphNodeId,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphNode {
    pub id: GraphNodeId,
    pub title: String,
    pub path: Option<String>,
    pub category: Option<String>,
    pub status: Option<MemoryStatus>,
    pub updated_at: Option<UtcTimestamp>,
    #[schemars(regex(pattern = "^[0-9a-f]{64}(?![\\s\\S])"))]
    pub content_hash: Option<String>,
    pub radius: f64,
    pub neighbors_total: u32,
    pub neighbors_visible: u32,
    pub neighbors_drawn: u32,
    pub standing: bool,
    pub pending: bool,
    pub dimmed: bool,
    pub offline: bool,
    pub recovery_action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<GraphWeight>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<GraphTag>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explicit_overflow: Option<[u32; 3]>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphWeight {
    pub display: f64,
    pub recall: f64,
    pub archive_factor: f64,
    pub statement_factor: f64,
    pub reference_neighbors: u32,
    pub archived_sources: u32,
    pub unknown_sources: u32,
    pub usage_history_missing: bool,
    #[serde(default)]
    pub effective_recall_days: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GraphTagSource {
    User,
    Automatic,
    LegacyUnknown,
    LegacyModel,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphTag {
    pub id: String,
    pub label: String,
    pub source: GraphTagSource,
    pub epoch: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphFacetDirection {
    pub facet: GraphFacet,
    pub from: Option<GraphNodeId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphLink {
    pub id: GraphLinkId,
    pub facets: Vec<GraphFacetDirection>,
    pub aggregate: Option<u32>,
    pub endpoint_hashes: Option<[String; 2]>,
    pub drawn: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_tier: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub q: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_strength: Option<f32>,
    #[serde(default)]
    pub degraded: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct GraphFilter {
    pub history: bool,
    pub project_events: bool,
    pub scope: Option<MemoryScope>,
    pub status: Option<MemoryStatus>,
    #[schemars(length(max = 100))]
    pub category: Option<String>,
    pub updated_since: Option<UtcTimestamp>,
    pub updated_until: Option<UtcTimestamp>,
    #[schemars(length(max = 7))]
    pub facets: Vec<GraphFacet>,
    #[schemars(length(max = 256))]
    pub search: Option<String>,
    #[schemars(length(max = 160))]
    pub tag_id: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct GraphOpenRequest {
    pub workspace_id: Option<WorkspaceId>,
    pub filter: GraphFilter,
    pub selected: Option<GraphNodeId>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphSession {
    pub subscription_id: ArtifactId,
    pub scope_epoch: GraphCounter,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphPullRequest {
    pub session: GraphSession,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interacting: Option<bool>,
    pub acknowledge_through: GraphCounter,
    pub base_graph_revision: Option<GraphCounter>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphPull {
    #[schemars(length(max = 4))]
    pub envelopes: Vec<GraphEnvelope>,
    pub resync: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphEnvelope {
    pub schema_version: u16,
    pub view_id: Option<WorkspaceId>,
    pub session: GraphSession,
    pub graph_generation: ArtifactId,
    pub layout_generation: ArtifactId,
    pub graph_revision: GraphCounter,
    pub layout_revision: GraphCounter,
    pub sequence: GraphCounter,
    pub base_graph_revision: Option<GraphCounter>,
    pub snapshot_id: ArtifactId,
    pub transaction_id: ArtifactId,
    pub payload: GraphPayload,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum GraphPayload {
    Begin {
        pending: bool,
        item_count: u32,
        selected: Option<GraphNodeId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        positions_unavailable: Option<String>,
    },
    Chunk {
        items: Vec<GraphItem>,
    },
    End {
        item_count: u32,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum GraphItem {
    PutNode { node: GraphNode },
    RemoveNode { id: GraphNodeId },
    PutLink { link: GraphLink },
    RemoveLink { id: GraphLinkId },
    Position { id: GraphNodeId, position: GraphPosition, expected_pin_revision: GraphCounter },
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphNeighborsRequest {
    pub session: GraphSession,
    pub graph_revision: GraphCounter,
    pub node: GraphNodeId,
    pub after: Option<GraphNodeId>,
    #[schemars(range(min = 1, max = 128))]
    #[serde(deserialize_with = "deserialize_page_size")]
    pub limit: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphNeighbors {
    pub session: GraphSession,
    pub graph_revision: GraphCounter,
    pub nodes: Vec<GraphNode>,
    pub links: Vec<GraphLink>,
    pub next: Option<GraphNodeId>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphExplainRequest {
    pub session: GraphSession,
    pub graph_revision: GraphCounter,
    pub link: GraphLinkId,
    pub facet: GraphFacet,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphExplanation {
    pub session: GraphSession,
    pub graph_revision: GraphCounter,
    pub facet: GraphFacet,
    pub core: Option<f32>,
    pub strength: Option<f32>,
    pub time: Option<f32>,
    pub path: Option<f32>,
    pub tags: Option<f32>,
    pub source: Option<f32>,
    pub shared_key: Option<String>,
    pub association: Option<GraphAssociationExplanation>,
    pub endpoint_hashes: Option<[String; 2]>,
    pub explicit_source: Option<GraphNodeId>,
    pub aggregate: Option<u32>,
    pub pending: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphEvidenceSpan {
    pub title: bool,
    pub start: u32,
    pub end: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphSharedWord {
    pub term: String,
    pub left: Vec<GraphEvidenceSpan>,
    pub right: Vec<GraphEvidenceSpan>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphSegmentPair {
    pub left: GraphEvidenceSpan,
    pub right: GraphEvidenceSpan,
    pub cosine: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphAssociationExplanation {
    pub shared_words: Vec<GraphSharedWord>,
    pub r: f64,
    pub s: Option<f64>,
    pub coverage: Option<[f64; 2]>,
    pub q: f32,
    pub weighted_q: f32,
    pub display: f32,
    pub best_segments: Option<GraphSegmentPair>,
    /// A sampled result describes the best pair among the evaluated representative segments.
    pub sampled: bool,
    pub semantic_status: String,
    pub left_weight: Option<GraphWeight>,
    pub right_weight: Option<GraphWeight>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphListRequest {
    pub session: GraphSession,
    pub graph_revision: GraphCounter,
    pub after: Option<GraphNodeId>,
    #[schemars(range(min = 1, max = 128))]
    #[serde(deserialize_with = "deserialize_page_size")]
    pub limit: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphList {
    pub session: GraphSession,
    pub graph_revision: GraphCounter,
    pub rows: Vec<GraphNode>,
    pub selected: Option<GraphNodeId>,
    pub next: Option<GraphNodeId>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphTagsRequest {
    pub session: GraphSession,
    pub graph_revision: GraphCounter,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphFitRequest {
    pub session: GraphSession,
    pub graph_revision: GraphCounter,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphCamera {
    pub x: f64,
    pub y: f64,
    pub zoom: f64,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphFit {
    pub session: GraphSession,
    pub graph_revision: GraphCounter,
    pub camera: Option<GraphCamera>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphDetailsRequest {
    pub session: GraphSession,
    pub graph_revision: GraphCounter,
    pub node: GraphNodeId,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphDetails {
    pub session: GraphSession,
    pub graph_revision: GraphCounter,
    pub vault: VaultScope,
    pub note: crate::MemoryRead,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graph_counter_keeps_the_full_u64_on_the_wire() {
        let max = GraphCounter::new(u64::MAX);
        assert_eq!(serde_json::to_string(&max).expect("counter JSON"), "\"18446744073709551615\"");
        assert_eq!(
            serde_json::from_str::<GraphCounter>("\"18446744073709551615\"").expect("u64 maximum"),
            max
        );
        for invalid in ["18446744073709551615", "\"18446744073709551616\"", "\"00\"", "\"+1\""] {
            assert!(serde_json::from_str::<GraphCounter>(invalid).is_err());
        }
    }
}
