//! The forms a compaction request may take, and what each must satisfy before it is sent.
use aura_model_domain::{LogicalModelRequestError, ModelOutputFormat};

use super::{
    CompactionExecutionFailure, ContextCompactionOperationSpec, PreparedCompactionModelAttempt,
};

/// P06 §30.2 sent a
/// compaction with `tools=[]` and only its sources (`Isolated`). `SessionPrefix` is the request the
/// step would have sent — its instructions, tools, attachments and conversation unchanged, so the
/// provider's cache of them is used again — with the compaction asked after it as its closing
/// question, which no tool may answer. A tool call in the answer fails the attempt like any
/// malformed answer; nothing it asks for runs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CompactionRequestShape {
    Isolated,
    SessionPrefix,
}

pub(super) fn validate_prepared_compaction_attempt(
    operation: &ContextCompactionOperationSpec,
    attempt: &PreparedCompactionModelAttempt,
) -> Result<(), CompactionExecutionFailure> {
    let logical = &attempt.logical_request;
    let execution = &attempt.execution_snapshot;
    let isolated = attempt.shape == CompactionRequestShape::Isolated;
    if let Err(error) = logical.validate_contract_shape() {
        return Err(invalid(logical_reason(error)));
    }
    let checks = [
        (
            !(1..=aura_context_domain::MAX_COMPACTION_ATTEMPTS).contains(&attempt.attempt_ordinal),
            "attempt_ordinal",
        ),
        (isolated && !logical.tool_schema_set.tools.is_empty(), "isolated_tools"),
        (isolated && !logical.attachments.is_empty(), "isolated_attachments"),
        (isolated == logical.closing_question.is_some(), "closing_question"),
        (isolated && !logical.closing_exchange.is_empty(), "isolated_closing_exchange"),
        (isolated && logical.provider_continuation.is_some(), "isolated_continuation"),
        (!matches!(logical.output_request.format, ModelOutputFormat::Text), "output_format"),
        (logical.model_step_id != execution.model_step_id, "model_step"),
        (logical.execution_snapshot_id != execution.id, "execution_snapshot"),
        (logical.context_snapshot_id != execution.context_snapshot_id, "context_snapshot"),
        (execution.model_profile_id != operation.model_profile_id, "model_profile"),
        (execution.context_snapshot_id == operation.source_context_snapshot_id, "source_snapshot"),
        (
            attempt.egress_manifest.context_snapshot_id != execution.context_snapshot_id,
            "egress_snapshot",
        ),
    ];
    match checks.into_iter().find(|(failed, _)| *failed) {
        Some((_, reason)) => Err(invalid(reason)),
        None => Ok(()),
    }
}

fn invalid(reason: &'static str) -> CompactionExecutionFailure {
    CompactionExecutionFailure {
        code: "context.compaction.attempt_invalid".to_owned(),
        reason: Some(reason),
        retryable: false,
        side_effect_unknown: false,
    }
}

fn logical_reason(error: LogicalModelRequestError) -> &'static str {
    use LogicalModelRequestError::*;
    match error {
        InvalidToolOrder => "tool_order",
        InvalidToolName => "tool_name",
        InvalidToolVersion => "tool_version",
        InvalidSchema => "schema",
        InvalidAssistantContent => "assistant_content",
        DuplicateToolCallId => "duplicate_tool_call",
        InvalidToolArguments => "tool_arguments",
        InvalidAttachmentMetadata => "attachment_metadata",
        InvalidInstructionEnvelope => "instruction_envelope",
        InvalidTaskStateReplay => "task_state_replay",
        InvalidClosingQuestion => "closing_question",
        InvalidOutputLimit => "output_limit",
        AttachmentsNotResolved => "attachments_not_resolved",
        ResolvedAttachmentMismatch => "resolved_attachment",
        ProviderArgumentsEnvelopeInvalid => "provider_arguments_envelope",
    }
}
