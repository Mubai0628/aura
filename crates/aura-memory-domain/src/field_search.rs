use crate::{MemoryAssociationReference, MemoryReplacementReference, MemoryScope, MemoryStatus};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(
    Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum MemorySearchField {
    Body,
    Title,
    Filename,
    Tag,
    CreatedAt,
    UpdatedAt,
    LastConfirmedAt,
}

/// Match basename text without treating every Markdown suffix as a hit for "m", "d" or "md".
/// A whole .md suffix is only useful with a separate, identifying condition.
pub fn matches_memory_filename(name: &str, fragment: &str) -> bool {
    let name = name.to_lowercase();
    let fragment = fragment.to_lowercase();
    let stem = name.strip_suffix(".md").unwrap_or(&name);
    name.find(&fragment).is_some_and(|start| start < stem.len() || fragment == ".md")
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemorySearchInput {
    /// One Vault for the whole batch.
    pub scope: MemoryScope,
    /// Independent facts in result order. Up to 100 matching notes shared fairly across groups.
    #[schemars(length(min = 1, max = 10))]
    pub queries: Vec<MemoryFieldQuery>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryFieldQuery {
    /// Match any selected field. All text terms must occur within the same field.
    #[schemars(length(min = 1, max = 7))]
    pub fields: Vec<MemorySearchField>,
    /// Body/title: all space-separated literals. Filename: stem fragment or name with extension. Tag: exact label. UTC: YYYY, YYYY-MM or YYYY-MM-DD.
    #[schemars(length(min = 1, max = 256))]
    pub query: String,
    /// Optional same-note qualifier. Use for generic text such as a format or label shared by several subjects.
    pub subject: Option<MemorySearchSubject>,
    /// Optional exact category.
    pub category: Option<String>,
    /// Optional maximum for this group. Omit for 5 hits.
    #[schemars(range(min = 1, max = 100))]
    pub limit: Option<u32>,
    /// Omit for current notes (active and conflicted). Select one exact status only when the request calls for that state.
    pub status: Option<MemoryStatus>,
    /// Include separate graph references for association lookup.
    #[serde(default)]
    pub include_related: bool,
}

/// A second typed condition that must match the same note revision as the primary query.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemorySearchSubject {
    /// Match any of these fields, independently of the primary fields.
    #[schemars(length(min = 1, max = 7))]
    pub fields: Vec<MemorySearchField>,
    /// Distinctive subject using the same literal, tag, filename or date syntax.
    #[schemars(length(min = 1, max = 256))]
    pub query: String,
}

impl MemoryFieldQuery {
    pub fn hit_limit(&self) -> usize {
        self.limit.unwrap_or(5) as usize
    }
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemorySearchToolResult {
    pub scope: MemoryScope,
    /// One group per query, including empty groups, in input order.
    pub results: Vec<MemoryQueryResult>,
}

#[derive(Clone, Debug, Default, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryQueryResult {
    pub hits: Vec<MemorySearchToolHit>,
    /// Another verified match exists beyond this query's limit.
    pub more: bool,
    /// Index or revision changes prevented complete verification.
    pub incomplete: bool,
    #[serde(default, skip_serializing_if = "crate::recall::no_withheld")]
    pub withheld_for_credentials: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<String>,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemorySearchToolHit {
    /// Conversation number accepted by memory.read.
    pub reference: String,
    pub path: String,
    pub title: String,
    pub metadata: MemoryHitMetadata,
    pub hash: String,
    /// Only fields that matched this version, in the requested order.
    pub matches: Vec<MemoryFieldMatch>,
    /// Separate subject evidence, present only for a qualified lookup.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subject_matches: Vec<MemoryFieldMatch>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub superseded_by: Vec<MemoryReplacementReference>,
    /// Optional graph neighbors, distinct from direct matches.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub related: Vec<MemoryAssociationReference>,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryHitMetadata {
    pub id: aura_domain_common::MemoryId,
    pub status: MemoryStatus,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conflicts_with_ids: Vec<aura_domain_common::MemoryId>,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryFieldMatch {
    pub field: MemorySearchField,
    /// Matching text or exact metadata value.
    pub evidence: String,
}
