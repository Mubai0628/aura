use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphHiddenRequest {
    pub workspace_id: Option<WorkspaceId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphHiddenResult {
    pub links: Vec<GraphLinkId>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphVisibilityRequest {
    pub workspace_id: Option<WorkspaceId>,
    pub link: GraphLinkId,
    pub hidden: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphVisibilityResult {
    pub changed: bool,
    pub undo: Option<GraphVisibilityRequest>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphWikiRequest {
    pub session: GraphSession,
    pub graph_revision: GraphCounter,
    pub from: GraphNodeId,
    pub to: GraphNodeId,
    #[schemars(regex(pattern = "^[0-9a-f]{64}(?![\\s\\S])"))]
    pub expected_hash: String,
    pub present: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum GraphWikiResult {
    Applied { owner: GraphNodeId, content_hash: String, undo: Option<GraphWikiRequest> },
    Conflict { owner: GraphNodeId, current: Box<crate::MemoryRead> },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphTagsResult {
    pub tags: Vec<GraphTag>,
    pub pending: bool,
}
