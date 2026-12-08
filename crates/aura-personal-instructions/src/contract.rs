use aura_domain_common::ContentHash;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PersonalInstructionsIssue {
    TooLarge { limit_bytes: u64 },
    Secret { credential_kind: String },
    Unreadable { reason: String },
}

#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PersonalInstructionsView {
    pub directory: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory_identity: Option<aura_domain_common::FileIdentity>,
    pub content: Option<String>,
    pub hash: Option<ContentHash>,
    pub previous_hash: Option<ContentHash>,
    pub issue: Option<PersonalInstructionsIssue>,
    pub can_edit: bool,
}

#[derive(Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PersonalInstructionsSave {
    pub expected_hash: Option<ContentHash>,
    pub content: String,
}

#[derive(Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PersonalInstructionsRestore {
    pub expected_hash: Option<ContentHash>,
    pub previous_hash: ContentHash,
}
