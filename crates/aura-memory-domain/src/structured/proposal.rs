use super::*;
use serde_json::Value;

// The envelope accepts malformed members so they can be diagnosed independently after admission
// through the shared tool validator. The same authoring guide is used in both model entry points.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(transparent)]
pub struct StructuredEvidenceProposal(pub(super) Value);

pub const STRUCTURED_EVIDENCE_INSTRUCTIONS: &str = "structured_evidence (per note): add it whenever the body names a concrete person, team, project, service, file or code symbol, or a scheduled, recurring or dated event; leave it out only when the note names nothing concrete. It is an object with any of subjects, events and engineering_mentions. Every subject, event, condition and engineering mention has its own evidence: [{field:\"body\",quote:\"<verbatim excerpt of the final Markdown body>\"}]. Subjects: local_mention_id (ASCII, such as s1), kind_hint (person, team, project, service, document, or code_object for code), label, role (primary, participant or mentioned), optional namespace_hint, source_identity_hint, focus_hint, aliases. Events: local_event_id (ASCII, such as e1), event_kind_hint, granularity_hint (occurrence, parent_process for a recurring or ongoing process, or phase), optional parent_event_local_ref, source_event_identity_hint, participant_mentions (local_mention_id values of subjects in this note), occurrence_interval or phase_time ({start,end} in RFC 3339), conditions ([{label,evidence}]). Engineering mentions: path_or_symbol, optional repository_hint; the quote contains that path or symbol. Example: {\"subjects\":[{\"local_mention_id\":\"s1\",\"kind_hint\":\"service\",\"label\":\"billing service\",\"role\":\"primary\",\"evidence\":[{\"field\":\"body\",\"quote\":\"billing service\"}]}],\"events\":[{\"local_event_id\":\"e1\",\"event_kind_hint\":\"invoice_run\",\"granularity_hint\":\"parent_process\",\"participant_mentions\":[\"s1\"],\"evidence\":[{\"field\":\"body\",\"quote\":\"sends invoices every Friday\"}]}],\"engineering_mentions\":[{\"path_or_symbol\":\"src/billing/invoice.rs\",\"evidence\":[{\"field\":\"body\",\"quote\":\"src/billing/invoice.rs\"}]}]}. Each list holds at most 16 members, each member at most 4 quotes of under 512 bytes. Use only what the note states and leave out any field you are unsure of. Aura computes hashes, IDs and byte offsets. Malformed or unsupported items are skipped and reported without blocking the write.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SubjectProposal {
    pub local_mention_id: String,
    pub kind_hint: String,
    pub label: String,
    pub namespace_hint: Option<String>,
    pub source_identity_hint: Option<String>,
    pub role: SubjectRole,
    pub focus_hint: Option<String>,
    #[serde(default)]
    pub aliases: Vec<String>,
    pub evidence: Vec<QuoteProposal>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct EventProposal {
    pub local_event_id: String,
    pub event_kind_hint: String,
    pub granularity_hint: EventGranularity,
    pub parent_event_local_ref: Option<String>,
    pub source_event_identity_hint: Option<String>,
    #[serde(default)]
    pub participant_mentions: Vec<Value>,
    pub occurrence_interval: Option<Value>,
    pub phase_time: Option<Value>,
    #[serde(default)]
    pub conditions: Vec<Value>,
    pub evidence: Vec<QuoteProposal>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ConditionProposal {
    pub label: String,
    pub evidence: Vec<QuoteProposal>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct EngineeringProposal {
    pub path_or_symbol: String,
    pub repository_hint: Option<String>,
    pub evidence: Vec<QuoteProposal>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct QuoteProposal {
    pub field: QuoteField,
    pub quote: String,
}
