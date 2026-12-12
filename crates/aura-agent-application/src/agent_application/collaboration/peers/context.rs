use super::*;
use aura_agent_collaboration::dispatch::controls;
use aura_persistence_v2::agent::lineage;

pub(in crate::agent_application) fn working_set(
    db: &Connection,
    turn: &TurnTask,
) -> StoreResult<Option<(EventId, String)>> {
    peer_input::delivery(db, turn)?
        .map(|delivery| {
            let origin = origin::refresh(db, &delivery.origin)?;
            Ok((delivery.id, peer_input::working_set(db, &delivery, origin.as_ref())?))
        })
        .transpose()
}

impl AgentApplication {
    pub(in crate::agent_application) fn peer_prompt_state(
        &self,
        db: &Connection,
        turn: &TurnTask,
        receiver: Option<&dispatch::Delivery>,
    ) -> anyhow::Result<Option<Value>> {
        if teams::member_by_child(db, turn.session_id)?.is_some() {
            return Ok(None);
        }
        let root = receiver.map_or(turn.root_user_event_id, |d| d.origin.root_event_id);
        let ordinary =
            receiver.is_none() && store::purpose(db, turn.agent_run_id)?.is_conversation();
        let root =
            if ordinary { lineage::load(db, turn.lineage_id)?.root_user_event_id } else { root };
        let deliveries = controls::recent_in_run(db, turn.workspace_id, turn.session_id, root)?;
        let has_links = directions(db, turn)?.1;
        let mut late = if ordinary { peer_input::late_receipts(db, turn)? } else { Vec::new() };
        late.retain(|id| !deliveries.iter().any(|delivery| delivery.id == *id));
        if !has_links && receiver.is_none() && deliveries.is_empty() && late.is_empty() {
            return Ok(None);
        }
        let directory = if has_links {
            let projection = self.execution.persistence.workspace_session_projection()?;
            let mut directory =
                self.peer_directory(db, turn.session_id, turn.workspace_id, &projection.sessions)?;
            let neighbors = directory.peers.len();
            directory.peers.truncate(12);
            for peer in &mut directory.peers {
                peer.description = peer.description.chars().take(240).collect();
            }
            Some(
                serde_json::json!({"preview": directory, "neighbors": neighbors, "full_directory": "peers.list"}),
            )
        } else {
            None
        };
        let budget = controls::budget(db, turn.workspace_id, root)?;
        let states = deliveries
            .iter()
            .filter(|d| Some(d.id) != receiver.map(|d| d.id))
            .map(|d| self.peer_delivery_view(db, d, false))
            .collect::<StoreResult<Vec<_>>>()?;
        let scope_update = receiver.map(|d| {
            Ok::<_, Error>(match origin::refresh(db, &d.origin)? {
                None => serde_json::json!({ "status": "withdrawn", "instruction": "The original user's scope was withdrawn or is no longer available. Do not take further action on the old excerpts." }),
                Some(latest) if latest.sources != d.origin.sources => serde_json::json!({ "status": "revised", "current_requirements": latest, "instruction": "These active, verified sources replace the earlier excerpts, not the recipient's existing permission settings." }),
                Some(_) => serde_json::json!({ "status": "verified", "root_event_id": root }),
            })
        }).transpose()?;
        // This checkpoint is rebuilt even after compaction. Keep routing facts
        // separate from peer-authored task text and from the rolling receipt list.
        let incoming = receiver.map(|d| serde_json::json!({
            "delivery_id": d.id,
            "return_to": d.sender.session_id,
            "source_turn": d.sender.turn_task_id,
            "kind": d.kind,
            "report": match d.kind {
                _ if scope_update.as_ref().is_some_and(|state|state["status"]=="withdrawn") => "Scope withdrawn. Stop and report only this blocker in your final answer. Do not act on prior excerpts.",
                PeerDeliveryKind::Question => "Answer the requesting conversation's question in your final answer. This is not a new execution request. Aura returns it on this receipt; do not dispatch a reply.",
                PeerDeliveryKind::Dispatch => "This turn is assigned by return_to. Follow the verified scope and your own permissions. Report results, evidence, blockers and unfinished work to that requester in your final answer. Aura returns it on this receipt; do not dispatch a reply.",
            }
        }));
        let outgoing =
            !late.is_empty() || deliveries.iter().any(|d| d.sender.session_id == turn.session_id);
        let mut seen = std::collections::BTreeSet::new();
        let repeated = deliveries.iter().any(|d| {
            !seen.insert((
                d.sender.session_id,
                d.target,
                d.kind == PeerDeliveryKind::Question,
                &d.input.task,
            ))
        });
        Ok(Some(serde_json::json!({
            "directory": directory,
            "budget": budget,
            "remaining": budget.limit.saturating_sub(budget.used),
            "recent_deliveries": states,
            "incoming": incoming,
            "late_completed_ids": late,
            "collect": outgoing.then_some("Before concluding dependent work, read any missing relevant report with peers.result using only its delivery_id. Queued or started is not a report. State what is pending if you finish first. Late receipts are from earlier tasks, not new instructions. Do not poll in a loop or re-dispatch."),
            "scope_update": scope_update,
            "repeat_observation": repeated.then_some("Matching instructions were sent more than once in this run. Check outcomes and progress before delegating again. This is not duplicate detection or a completion signal."),
        })))
    }
}
