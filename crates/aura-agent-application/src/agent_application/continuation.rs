//! Allocate one independent run against a verified interruption without accepting new user input.
use super::*;
use aura_core_base::append_core_log;
use aura_core_broker::agent_store::StoreStep;
use aura_persistence_v2::agent::restart_continuation::{self as record, Decision};
use aura_persistence_v2::agent::resumption;

impl AgentApplication {
    /// Starts [`Self::continue_after_restart`] on its own task, once per process: Core calls it
    /// after its own startup when Main passed the restart's cause.
    pub fn continue_after_restart_once(self: &Arc<Self>, cause: CoreRestartCause) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        let app = Arc::clone(self);
        ONCE.call_once(|| {
            drop(tokio::spawn(async move {
                app.continue_after_restart(cause).await;
            }));
        });
    }

    /// Continues the turns this process's start cut off, once, after Main said Core restarted
    /// while Aura stayed open (`cause`). A task already continued twice in the last half hour, or
    /// cut off again within two minutes of being continued, is left for the user's 继续. A cut-off
    /// peer send with no known verdict is left for reconciliation; its outbox is independent.
    pub async fn continue_after_restart(
        self: &Arc<Self>,
        cause: CoreRestartCause,
    ) -> Vec<(TurnTaskId, Decision)> {
        let interrupted = self
            .startup_interrupted
            .lock()
            .map(|mut turns| std::mem::take(&mut *turns))
            .unwrap_or_default();
        let restarted_at = UtcTimestamp::now();
        let mut decisions = Vec::with_capacity(interrupted.len());
        for cut in interrupted {
            let turn = cut.turn_task_id;
            let decided = self
                .store
                .read(StoreStep::operation("agent.continue.decide"), move |db| {
                    record::decide(db, turn, restarted_at)
                })
                .await;
            let decision = match decided {
                Ok(decision) => decision,
                Err(error) => {
                    note_continuation(turn, cause, "decide_failed", Some(&error.to_string()));
                    continue;
                }
            };
            let outcome = if decision == Decision::Continue {
                let automatic = Some((cause, restarted_at));
                match self
                    .start_continuation(
                        CommandInvocationId::new(),
                        AgentContinueRequest {
                            session_id: cut.session_id,
                            turn_task_id: turn,
                            expected_revision: None,
                            confirmed_through: None,
                            reviewed_interruption: None,
                            root_user_event_id: None,
                        },
                        automatic,
                    )
                    .await
                {
                    Ok(_) => "continued",
                    Err(error) => {
                        note_continuation(turn, cause, "start_failed", Some(&error.to_string()));
                        decisions.push((turn, decision));
                        continue;
                    }
                }
            } else {
                match decision {
                    Decision::LimitReached => "limit_reached",
                    Decision::RestartLoop => "restart_loop",
                    Decision::UnsettledPeerDelivery => "unsettled_peer_delivery",
                    _ => "moved",
                }
            };
            note_continuation(turn, cause, outcome, None);
            decisions.push((turn, decision));
        }
        decisions
    }

    /// The desktop binds a manual action to the version and immutable input it displayed.
    pub async fn continue_turn(
        self: &Arc<Self>,
        command: CommandInvocationId,
        request: AgentContinueRequest,
    ) -> anyhow::Result<AgentRunProjection> {
        self.start_continuation(command, request, None).await
    }

    async fn start_continuation(
        self: &Arc<Self>,
        command: CommandInvocationId,
        request: AgentContinueRequest,
        automatic: Option<(CoreRestartCause, UtcTimestamp)>,
    ) -> anyhow::Result<AgentRunProjection> {
        let session_id = request.session_id;
        let after = request.turn_task_id;
        let confirmed = request.confirmed_through;
        let reviewing = request.reviewed_interruption.is_some();
        self.ensure_session(session_id).await?;
        let core_started_at = Self::core_process_started_at();
        let (point, mut configured, existing) = self
            .store
            .read(StoreStep::operation("agent.continue.check"), move |db| {
                let source = turns::load(db, after)?;
                let point = resumption::ResumePoint::from(&source);
                let current = request.expected_revision == Some(point.revision)
                    && request.root_user_event_id == Some(point.root_user_event_id);
                let legacy_restart = request.expected_revision.is_none()
                    && request.root_user_event_id.is_none()
                    && record::cut_off(db, after)?;
                if point.session_id != session_id
                    || reviewing && (!current || automatic.is_some())
                    || !current && (!legacy_restart || confirmed.is_some())
                {
                    return Err(aura_persistence_core::PersistenceCoreError::Invalid(
                        "agent.continue_stale",
                    ));
                }
                let successor = resumption::successor(db, point)?;
                if successor.is_none() {
                    if automatic.is_some() {
                        resumption::verify(db, point, confirmed)?;
                    } else if reviewing {
                        resumption::require_interruption(db, point, confirmed)?;
                    } else {
                        resumption::verify_manual(
                            db,
                            point,
                            confirmed,
                            Some(core_started_at),
                            |pid, started| super::changes::observe_process(pid, started).0,
                        )?;
                    }
                }
                Ok((point, store::configuration(db, source.agent_run_id)?, successor))
            })
            .await?;
        if let Some(agent_run_id) = existing {
            return Ok(self.status(&AgentRunRequest { session_id, agent_run_id }).await?);
        }
        let binding = self.execution.persistence.session_model_binding(session_id)?;
        if configured.purpose == AgentTaskPurpose::PeerDispatch {
            anyhow::ensure!(
                automatic.is_none() && binding.is_some(),
                "agent.continue_peer_unavailable"
            );
        }
        let model = binding.map_or(configured.request.model_profile_id, |b| b.model_profile_id);
        self.preflight_temporary_start(session_id, configured.purpose, model).await?;
        anyhow::ensure!(
            self.p05
                .model_config
                .snapshot()?
                .registry
                .models
                .get(&model)
                .is_some_and(|m| m.enabled),
            "model.profile_unavailable"
        );
        let at = UtcTimestamp::now();
        let bundle = aura_prompt_runtime::freeze_prompt_bundle(
            &aura_prompt_runtime::ValidatedPromptBundle::embedded()?,
            &self.settings.prompt_snapshot()?,
            TurnTaskId::new(),
            env!("CARGO_PKG_VERSION"),
            at,
        )?;
        // References, attachments and the sender remain on the original event. No user
        // acceptance hook or file import runs a second time.
        configured.request.model_profile_id = model;
        configured.tool_settings = self.settings.tool_settings_snapshot()?;
        // Hold off other Aura publishers until this exact file revision and the
        // immutable operation bindings are both checked on the claim path.
        let mut reservation = None;
        let reviewed = if let Some(ack) = request.reviewed_interruption {
            reservation = Some(self.reserve_changes(session_id).await?);
            let snapshot = self
                .change_preview(AgentChangeRequest {
                    session_id,
                    turn_task_id: after,
                    since_user_event_id: None,
                })
                .await?;
            Some(
                resumption::ReviewedInterruption::checked(
                    ack,
                    &snapshot,
                    confirmed.unwrap_or(after),
                )
                .map_err(|_| anyhow::anyhow!("agent.continue_review_changed"))?,
            )
        } else {
            None
        };
        let (agent_run_id, created) = self
            .store
            .write(StoreStep::operation("agent.continue.claim"), move |journal| {
                journal.database.unit_of_work(|tx| {
                    if let Some(run) = resumption::successor(tx, point)? {
                        return Ok((run, false));
                    }
                    super::team::require_start(tx, session_id)?;
                    if let Some((_, restarted)) = automatic
                        && record::decide(tx, after, restarted)? != Decision::Continue
                    {
                        return Err(aura_persistence_core::PersistenceCoreError::Conflict);
                    }
                    for artifact in &bundle.artifacts {
                        aura_persistence_core::artifact::put(
                            tx,
                            artifact.artifact_id,
                            &bundle.snapshot.id.to_string(),
                            &artifact.media_type,
                            &artifact.bytes,
                            at,
                        )?;
                    }
                    aura_persistence_v2::context::insert_bundle(tx, session_id, &bundle.snapshot)?;
                    // No other submission or restore can enter this writer until commit.
                    drop(reservation);
                    let turn = if automatic.is_none() && reviewed.is_none() {
                        resumption::start_manual(
                            tx,
                            point,
                            confirmed,
                            Some(core_started_at),
                            |pid, started| super::changes::observe_process(pid, started).0,
                            bundle.snapshot.id,
                            at,
                        )?
                    } else {
                        resumption::start(
                            tx,
                            point,
                            confirmed,
                            reviewed.as_ref(),
                            bundle.snapshot.id,
                            at,
                        )?
                    };
                    if let Some((cause, restarted_at)) = automatic {
                        record::record(tx, turn.turn_task_id, after, cause, restarted_at, at)?;
                        aura_persistence_v2::agent::inbox::resume(tx, session_id, at)?;
                    }
                    configured.request.mode = turn.mode;
                    store::configure(tx, turn.agent_run_id, &configured, command, at)?;
                    Ok::<_, aura_persistence_core::PersistenceCoreError>((turn.agent_run_id, true))
                })
            })
            .await?;
        if created {
            self.launch(agent_run_id)?;
        }
        Ok(self.status(&AgentRunRequest { session_id, agent_run_id }).await?)
    }
}

fn note_continuation(
    turn: TurnTaskId,
    cause: CoreRestartCause,
    outcome: &str,
    error: Option<&str>,
) {
    append_core_log(
        "auto_continue",
        serde_json::json!({
            "turn": turn.to_string(),
            "cause": cause,
            "outcome": outcome,
            "error": error.map(|text| text.chars().take(200).collect::<String>()),
        }),
    );
}
