use aura_domain_common::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Why Main started a new Core while Aura stayed open: the Core exited by itself, Main ended it
/// after a silent and idle minute, its channel could not be recovered, or the user asked for
/// 立即重启. Main passes it to the new Core, which then continues the turns the restart cut off.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CoreRestartCause {
    Crash,
    Unresponsive,
    TransportLost,
    UserRestart,
}

impl CoreRestartCause {
    /// The value of Core's `--continue-after=` argument.
    #[must_use]
    pub fn parse_argument(value: &str) -> Option<Self> {
        match value {
            "crash" => Some(Self::Crash),
            "unresponsive" => Some(Self::Unresponsive),
            "transport_lost" => Some(Self::TransportLost),
            "user_restart" => Some(Self::UserRestart),
            _ => None,
        }
    }
}

/// The turn's "继续" was sent by Aura itself after Core restarted, and why it restarted.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AgentAutoContinuedView {
    pub cause: CoreRestartCause,
    pub restarted_at: UtcTimestamp,
}

/// Bind a manual continuation to the immutable root and the displayed attempt.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AgentContinueRequest {
    pub session_id: SessionId,
    /// The interrupted attempt the user selected.
    pub turn_task_id: TurnTaskId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_user_event_id: Option<EventId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_revision: Option<Revision>,
    /// Required when the user reviewed intervening turns before resuming an older task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirmed_through: Option<TurnTaskId>,
    /// An explicit manual choice to skip the reviewed commands and keep current files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed_interruption: Option<ContentHash>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AgentSubmissionProbe {
    pub session_id: SessionId,
    pub command_invocation_id: CommandInvocationId,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AgentSubmissionReceipt {
    pub accepted: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SubmissionAction {
    Inspect,
    Retry,
    Discard,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AgentSubmissionResolution {
    pub session_id: SessionId,
    pub action: SubmissionAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<CorrelationId>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SubmissionState {
    None,
    Unaccepted,
    Reselect,
    Accepted,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AgentSubmissionView {
    pub state: SubmissionState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<CorrelationId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment_count: Option<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json, to_value};

    #[test]
    fn reviewed_interruption_is_a_digest_not_a_force_flag_and_legacy_requests_stay_unchanged() {
        let mut input =
            json!({ "session_id": SessionId::new(), "turn_task_id": TurnTaskId::new() });
        let legacy: AgentContinueRequest = from_value(input.clone()).expect("legacy continuation");
        assert_eq!(to_value(legacy).expect("legacy wire shape"), input);
        for invalid in [json!(true), json!("skip"), json!({"algorithm":"blake3","hex":"invalid"})] {
            input["reviewed_interruption"] = invalid;
            assert!(from_value::<AgentContinueRequest>(input.clone()).is_err());
        }
        input["expected_revision"] = json!(Revision::new(3));
        input["root_user_event_id"] = json!(EventId::new());
        input["reviewed_interruption"] = json!(ContentHash::blake3(b"confirmed preview"));
        let bound: AgentContinueRequest = from_value(input.clone()).expect("bound continuation");
        assert_eq!(to_value(bound).expect("reviewed wire shape"), input);
    }
}
