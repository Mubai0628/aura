//! Taking and settling the command claims of the requests on a connection. The ledger the
//! claims are taken from is `aura_core_base::command_claims`.
use anyhow::Result;
use aura_ipc::{AsyncPriorityQueue, JsonRpcRequest, JsonRpcResponse, QueuePriority};

#[cfg(test)]
pub(crate) use aura_core_base::command_claims::MAX_COMMAND_OUTCOMES;
pub(crate) use aura_core_base::command_claims::{
    CommandClaim, CommandFlights, CommandInvocationRefusal, CommandOutcomeLedger,
    command_invocation_refusal, dispatch_error, missing_id_error, paused_error,
};

use crate::{RuntimeState, try_send_json};
use aura_tool_service::p07_commands;

/// How a claimed command ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CommandSettlement {
    /// The command was handed to a handler: it may have had an effect, so an
    /// unrecorded result must stay *unknown* rather than be released.
    Ran,
    /// The request never reached a handler (refused for capacity, or dropped
    /// while still queued): nothing could have happened, so the claim is free.
    NeverRan,
}

/// Close out a command claim.
///
/// This is the rule that keeps a replay from executing a command twice while
/// still not inventing a result: a claim for work that never ran is released, a
/// claim for work that ran without a recorded outcome becomes an explicit
/// `Unknown` — which is both the honest answer to `runtime.command_outcome` and
/// what makes the next replay a conflict instead of a second execution.
pub(crate) fn settle_command_claim(
    state: &RuntimeState,
    claim: &CommandClaim,
    settlement: CommandSettlement,
) {
    let Ok(mut outcomes) = state.command_outcomes.lock() else {
        // A poisoned ledger cannot be trusted to record anything; leaving the
        // claim in place fails closed.
        return;
    };
    match settlement {
        CommandSettlement::NeverRan => outcomes.abandon(claim),
        CommandSettlement::Ran => outcomes.record_unknown(claim),
    }
}

/// Outcome of claiming a side-effecting request's CommandInvocationId.
pub(crate) enum CommandReservation {
    /// The request may run. The credential is present when this command needs one.
    Granted(Option<CommandClaim>),
    /// The id cannot be executed by this request, and the refusal has been
    /// answered. The request must not run.
    Refused,
}

/// Claim the right to execute a side-effecting request before it is dispatched.
///
/// This is the single entry point for taking a claim: the read loop uses it
/// before admitting a request, and an internal caller that reaches the handler
/// directly must use it too. Two requests that carry the same
/// CommandInvocationId cannot both execute — the second is refused with a
/// Conflict that says which of the two situations it is — and a duplicate's
/// refusal neither releases nor overwrites the original attempt.
pub(crate) async fn reserve_command_invocation(
    state: &RuntimeState,
    queue: &AsyncPriorityQueue,
    request: &JsonRpcRequest,
) -> Result<CommandReservation> {
    if !needs_command_claim(&request.method) {
        return Ok(CommandReservation::Granted(None));
    }
    let Some(command_invocation_id) = request.command_invocation_id else {
        let error = missing_id_error(request.id)?;
        // Non-blocking like every other reader-side answer: a full partition
        // must end the connection, not park the reader.
        try_send_json(queue, QueuePriority::P0, &JsonRpcResponse::failure(request.id, error))?;
        return Ok(CommandReservation::Refused);
    };
    let claim = {
        let mut outcomes = state
            .command_outcomes
            .lock()
            .map_err(|_| anyhow::anyhow!("command outcome ledger was poisoned"))?;
        outcomes.begin(command_invocation_id, request.id)
    };
    let Some(claim) = claim else {
        let refusal = state
            .command_outcomes
            .lock()
            .map_err(|_| anyhow::anyhow!("command outcome ledger was poisoned"))?
            .refusal_for(command_invocation_id);
        let error = command_invocation_refusal(
            request.id,
            command_invocation_id,
            refusal.unwrap_or(CommandInvocationRefusal::InFlight),
        )?;
        try_send_json(queue, QueuePriority::P0, &JsonRpcResponse::failure(request.id, error))?;
        return Ok(CommandReservation::Refused);
    };
    Ok(CommandReservation::Granted(Some(claim)))
}

/// Whether this method's execution must be claimed before it may run.
///
/// tool-mutation commands are excluded: they own their own command ledger,
/// and a second claim around them would be two answers to one question.
#[must_use]
pub(crate) fn needs_command_claim(method_name: &str) -> bool {
    aura_ipc::routes::records_command_outcome(method_name)
        && !p07_commands::ToolMutationControlServiceV1::handles_main_command(method_name)
}
