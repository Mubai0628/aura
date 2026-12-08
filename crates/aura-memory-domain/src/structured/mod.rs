//! Source evidence is optional Markdown metadata. Its derived view is revision-bound.
mod normalize;
mod proposal;
mod source;

pub use proposal::{STRUCTURED_EVIDENCE_INSTRUCTIONS, StructuredEvidenceProposal};
pub use source::MAX_STRUCTURED_EVIDENCE_BYTES;

use aura_domain_common::{ArtifactId, ContentHash, MemoryId, UtcTimestamp, WorkspaceId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

const SOURCE_SCHEMA_VERSION: u16 = 1;
const CANONICALIZATION_VERSION: u16 = 1;
const EXTRACTOR_VERSION: u16 = 1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StructureState {
    #[default]
    Missing,
    Bound,
    Unbound,
    Stale,
    Invalid,
    UnsupportedVersion,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StructuredEvidenceView {
    pub state: StructureState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declaration: Option<StructuredEvidence>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct StructuredEvidence {
    pub schema_version: u16,
    pub artifact_id: ArtifactId,
    pub producer: StructureProducer,
    pub input: StructureInput,
    pub subjects: Vec<StructuredSubject>,
    pub events: Vec<StructuredEvent>,
    pub engineering_mentions: Vec<EngineeringMention>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct StructureProducer {
    pub maintenance_run_id: Option<String>,
    pub extractor_version: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct StructureInput {
    pub canonicalization_version: u16,
    pub title_body_sha256: ContentHash,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct StructuredSubject {
    pub local_mention_id: String,
    pub kind_hint: String,
    pub label: String,
    pub namespace_hint: Option<String>,
    pub source_identity_hint: Option<String>,
    pub role: SubjectRole,
    pub focus_hint: Option<String>,
    pub aliases: Vec<String>,
    pub workspace_id: Option<WorkspaceId>,
    pub evidence: Vec<StructureQuote>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubjectRole {
    Primary,
    Participant,
    Mentioned,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct StructuredEvent {
    pub local_event_id: String,
    pub event_kind_hint: String,
    pub granularity_hint: EventGranularity,
    pub parent_event_local_ref: Option<String>,
    pub source_event_identity_hint: Option<String>,
    pub participant_mentions: Vec<String>,
    pub occurrence_interval: Option<OccurrenceInterval>,
    pub phase_time: Option<OccurrenceInterval>,
    pub conditions: Vec<StructuredCondition>,
    pub evidence: Vec<StructureQuote>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EventGranularity {
    Occurrence,
    ParentProcess,
    Phase,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct OccurrenceInterval {
    pub start: UtcTimestamp,
    pub end: UtcTimestamp,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct StructuredCondition {
    pub label: String,
    pub evidence: Vec<StructureQuote>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct EngineeringMention {
    pub path_or_symbol: String,
    pub repository_hint: Option<String>,
    pub workspace_id: Option<WorkspaceId>,
    pub evidence: Vec<StructureQuote>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QuoteField {
    Body,
    Title,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct StructureQuote {
    pub field: QuoteField,
    pub quote: String,
    pub span: Option<QuoteSpan>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct QuoteSpan {
    pub utf8_start: u32,
    pub utf8_end: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StructuredEvidenceIssue {
    pub memory_id: MemoryId,
    pub field: String,
    pub reason: StructureIssueReason,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StructureIssueReason {
    InvalidShape,
    QuoteNotFound,
    InvalidInterval,
    UnknownReference,
    DuplicateId,
    Limit,
    Credential,
    UnsupportedVersion,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemorySourceTimes {
    pub created_at: Option<UtcTimestamp>,
    pub updated_at: Option<UtcTimestamp>,
    pub last_confirmed_at: Option<UtcTimestamp>,
}
