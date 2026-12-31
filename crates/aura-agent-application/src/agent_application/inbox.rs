//! Desktop input lanes and queue scheduling. The queue never chooses a model,
//! a permission mode, or a special task mode.
use super::*;
use aura_agent_execution::agent_execution;
use aura_core_broker::agent_store::StoreStep;
use aura_persistence_v2::agent::{inbox, session};

impl AgentApplication {
    /// Durable intake, also after the process-local outcome ledger has gone away.
    pub async fn submission_receipt(
        self: &Arc<Self>,
        probe: AgentSubmissionProbe,
    ) -> anyhow::Result<AgentSubmissionReceipt> {
        self.ensure_session(probe.session_id).await?;
        Ok(self
            .store
            .read(StoreStep::operation("agent.submission.receipt"), move |db| {
                inbox::submission_receipt(db, &probe)
            })
            .await?)
    }

    /// Mirrors one primary-registry Session (and its Workspace) into the V2
    /// execution store.
    ///
    /// Both the queue path and the explicit mode-start path must use this, and
    /// the mirror follows the authority: an unnamed draft Session stays
    /// unnamed, and the title written by the first accepted message converges
    /// on the next agent call instead of drifting.
    pub(super) fn mirror_session(
        tx: &aura_persistence_core::Transaction<'_>,
        workspace: &aura_workspace_domain::WorkspaceSummary,
        metadata: &aura_workspace_domain::SessionSummary,
    ) -> aura_persistence_core::StoreResult<()> {
        if aura_persistence_v2::workspace::get(tx, workspace.workspace_id)?.is_none() {
            aura_persistence_v2::workspace::insert(tx, workspace)?;
        }
        let at = UtcTimestamp::now();
        match aura_persistence_v2::workspace::session(tx, metadata.session_id)? {
            Some(current) if current.title != metadata.title => {
                aura_persistence_v2::workspace::rename_session(
                    tx,
                    metadata.session_id,
                    &metadata.title,
                    at,
                )
            }
            Some(_) => Ok(()),
            None => aura_persistence_v2::workspace::insert_session(
                tx,
                &aura_persistence_v2::workspace::SessionMetadata {
                    id: metadata.session_id,
                    workspace_id: metadata.workspace_id,
                    title: metadata.title.clone(),
                    created_at: at,
                    updated_at: at,
                },
            ),
        }
    }

    pub async fn ensure_session(self: &Arc<Self>, id: SessionId) -> anyhow::Result<()> {
        let projection = self.execution.persistence.workspace_session_projection()?;
        let metadata = projection
            .sessions
            .iter()
            .find(|s| s.session_id == id)
            .ok_or_else(|| {
                anyhow::anyhow!("agent.session_missing: 找不到这个会话，它可能已被删除。")
            })?
            .clone();
        let workspace = projection
            .workspaces
            .iter()
            .find(|w| w.workspace_id == metadata.workspace_id)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "agent.workspace_missing: 找不到这个会话所在的工作区，它可能已被移除。"
                )
            })?
            .clone();
        // Every read
        // of a conversation wrote this mirror again, a transaction queued behind every other
        // write even when nothing had changed. It is written only when it differs.
        let (workspace_id, session_id, title) =
            (workspace.workspace_id, metadata.session_id, metadata.title.clone());
        let current = self
            .store
            .read(StoreStep::operation("agent.session.mirror_check"), move |db| {
                Ok(aura_persistence_v2::workspace::get(db, workspace_id)?.is_some()
                    && aura_persistence_v2::workspace::session(db, session_id)?
                        .is_some_and(|session| session.title == title))
            })
            .await?;
        if current {
            return Ok(());
        }
        self.store
            .write(StoreStep::operation("agent.session.mirror"), move |journal| {
                journal
                    .database
                    .unit_of_work(|tx| AgentApplication::mirror_session(tx, &workspace, &metadata))
            })
            .await?;
        Ok(())
    }

    /// The conversations with a turn under way, for the sidebar's running state, and how the
    /// turns the caller saw under way ended, for its notifications.
    pub async fn sessions_activity(
        self: &Arc<Self>,
        request: aura_agent_domain::AgentSessionsActivityRequest,
    ) -> anyhow::Result<AgentSessionsActivity> {
        let mut activity = self
            .store
            .read(StoreStep::operation("agent.sessions.activity"), move |db| {
                let mut activity =
                    aura_persistence_v2::agent::under_way::activity(db, &request.ended_turns)?;
                activity.peer_results = super::collaboration::unseen_results(db)?;
                Ok(activity)
            })
            .await?;
        self.input_waits(&mut activity);
        // The sidebar and Main already poll this read while the window is open.
        // Use that bounded cadence to retry pending peer outbox entries without
        // reopening a claimed run; receipt and global-switch checks still decide.
        self.wake_peer_queues().await?;
        Ok(activity)
    }

    /// Adds the conversations whose terminal asks the user for a secure input: they wait for
    /// the user as for an approval, though the request lives in Core's memory, not in a turn.
    pub fn input_waits(&self, activity: &mut AgentSessionsActivity) {
        activity.waiting_also(
            &self.commands.sensitive_input_sessions(),
            aura_agent_domain::AgentSessionWaitingFor::SensitiveInput,
        );
    }

    pub async fn inbox(
        self: &Arc<Self>,
        request: AgentSessionRequest,
    ) -> anyhow::Result<AgentInboxProjection> {
        self.ensure_session(request.session_id).await?;
        Ok(self
            .store
            .read(StoreStep::operation("agent.inbox.load"), move |db| {
                inbox::load(db, request.session_id)
            })
            .await?)
    }

    pub async fn submit(
        self: &Arc<Self>,
        command: CommandInvocationId,
        request: AgentSubmitRequest,
    ) -> anyhow::Result<AgentInboxProjection> {
        Ok(self.submit_sent(command, request, None).await?.0)
    }

    /// Sends a message as [`Self::submit`] does, marked as `sender`'s when the user did not type
    /// it, and says which message it queued: none when the command was sent before.
    pub async fn submit_sent(
        self: &Arc<Self>,
        command: CommandInvocationId,
        request: AgentSubmitRequest,
        sender: Option<MessageSender>,
    ) -> anyhow::Result<(AgentInboxProjection, Option<EventId>)> {
        self.ensure_session(request.session_id).await?;
        let repeated = request.clone();
        if self
            .store
            .read(StoreStep::operation("agent.inbox.submitted"), move |db| {
                inbox::submitted(db, command, &repeated)
            })
            .await?
        {
            let projection =
                self.inbox(AgentSessionRequest { session_id: request.session_id }).await?;
            return Ok((projection, None));
        }
        let lane = match request.destination {
            AgentInputLane::NextTurn => "next_turn",
            AgentInputLane::Addition { .. } => "addition",
        };
        let workspace = self.session_workspace(request.session_id);
        let skills = self.selected_skills(workspace, &request.skill_ids).await?;
        anyhow::ensure!(
            skills.entries.is_empty() || matches!(request.destination, AgentInputLane::NextTurn),
            "agent.skills_need_new_turn: 选择的 Skill 只在开始新的一轮时使用"
        );
        let references = self
            .resolve_references(request.session_id, workspace, &request.text, &request.references)
            .await?;
        // The pictures and files sent with the message, checked for the session's model.
        let model = self
            .execution
            .persistence
            .session_model_binding(request.session_id)?
            .map(|binding| binding.model_profile_id);
        let prepared = self
            .prepare_attachments(
                command,
                request.session_id,
                workspace,
                model,
                &request.attachments,
            )
            .await?;
        let rewrite =
            self.accept_message(request.session_id, workspace, &request.text, lane).await?;
        let stored = request.clone();
        let repeated = request.clone();
        // The message this command queued; none when it was sent before.
        let queued = self
            .accept_attachments(
                "agent.inbox.submit",
                request.session_id,
                prepared.grants,
                move |db| Ok(inbox::submitted(db, command, &repeated)?.then_some(None)),
                move |journal| {
                    journal.database.unit_of_work(|tx| {
                        let at = UtcTimestamp::now();
                        let fresh = !inbox::submitted(tx, command, &stored)?;
                        if fresh {
                            super::team::require_start(tx, stored.session_id)?;
                        }
                        let projection = inbox::submit_prepared(
                            tx,
                            command,
                            &stored,
                            &inbox::PreparedMessage {
                                skills: &skills.entries,
                                skill_texts: &skills.texts,
                                attachments: &prepared.values,
                                references: &references,
                                sender: sender.as_ref(),
                            },
                            at,
                        )?;
                        if let (Some(rewrite), Some(message)) =
                            (&rewrite, projection.messages.last())
                        {
                            let subject = message.message_id.to_string();
                            let event = aura_hooks::HookEvent::MessageBeforeAccept;
                            if aura_persistence_v2::hooks::decision(tx, &subject, event)?.is_none()
                            {
                                aura_persistence_v2::hooks::save_decision(
                                    tx, &subject, event, rewrite, at,
                                )?;
                            }
                        }
                        Ok::<_, aura_persistence_core::PersistenceCoreError>(
                            projection.messages.last().filter(|_| fresh).map(|m| m.message_id),
                        )
                    })
                },
            )
            .await?;
        self.schedule_inbox(request.session_id).await?;
        let projection = self.inbox(AgentSessionRequest { session_id: request.session_id }).await?;
        Ok((projection, queued))
    }

    /// The Skills chosen in the composer, checked and written out off the reactor (it reads
    /// folders).
    pub(super) async fn selected_skills(
        &self,
        workspace: Option<WorkspaceId>,
        ids: &[SkillInstanceId],
    ) -> anyhow::Result<agent_execution::skill_tools::ChosenSkills> {
        if ids.is_empty() {
            return Ok(agent_execution::skill_tools::ChosenSkills::default());
        }
        let runtime = agent_execution::skill_tools::runtime(&self.execution)?;
        let ids = ids.to_vec();
        tokio::task::spawn_blocking(move || {
            agent_execution::skill_tools::selected(&runtime, workspace, &ids)
        })
        .await?
    }

    pub async fn mutate_inbox(
        self: &Arc<Self>,
        command: CommandInvocationId,
        request: AgentInboxMutation,
    ) -> anyhow::Result<AgentInboxProjection> {
        self.ensure_session(request.session_id).await?;
        // An edited message is a new text: its Hooks decide again, and an old rewrite goes.
        let rewrite = match &request.action {
            AgentInboxAction::Edit { message_id, text } => {
                let workspace = self.session_workspace(request.session_id);
                Some((
                    *message_id,
                    self.accept_message(request.session_id, workspace, text, "edit").await?,
                ))
            }
            _ => None,
        };
        let boundary = self.execution.persistence.permission_change_lease(request.session_id).await;
        let stored = request.clone();
        self.store
            .write(StoreStep::operation("agent.inbox.mutate"), move |journal| {
                journal.database.unit_of_work(|tx| {
                    let at = UtcTimestamp::now();
                    let projection = inbox::mutate(tx, command, &stored, at)?;
                    if let Some((message, decision)) = &rewrite {
                        aura_persistence_v2::hooks::replace_decision(
                            tx,
                            &message.to_string(),
                            aura_hooks::HookEvent::MessageBeforeAccept,
                            decision.as_ref(),
                            at,
                        )?;
                    }
                    Ok::<_, aura_persistence_core::PersistenceCoreError>(projection)
                })
            })
            .await?;
        drop(boundary);
        if matches!(request.action, AgentInboxAction::Resume) {
            self.schedule_inbox(request.session_id).await?;
        }
        self.inbox(AgentSessionRequest { session_id: request.session_id }).await
    }

    pub(super) async fn drain_inbox(self: &Arc<Self>, id: SessionId) -> anyhow::Result<()> {
        let Some(_permit) = self.installer.scheduling(Some(id))? else { return Ok(()) };
        let pending = self
            .store
            .read(StoreStep::operation("agent.inbox.drain"), move |db| {
                if session::load(db, id)?.active_turn.is_some() || !super::team::can_start(db, id)?
                {
                    return Ok(None);
                }
                let pending = inbox::load(db, id)?;
                if pending.paused
                    || !pending.messages.iter().any(|m| m.destination == AgentInputLane::NextTurn)
                {
                    return Ok(None);
                }
                Ok(Some(pending))
            })
            .await?;
        let Some(pending) = pending else {
            return Ok(());
        };
        let profile = self
            .execution
            .persistence
            .session_model_binding(id)?
            .ok_or_else(|| anyhow::anyhow!("agent.model_binding_required"))?
            .model_profile_id;
        let first = pending
            .messages
            .iter()
            .find(|m| m.destination == AgentInputLane::NextTurn)
            .ok_or_else(|| anyhow::anyhow!("agent.queue_empty"))?;
        let result = self
            .start_input(
                CommandInvocationId::from_bytes(first.message_id.to_bytes()),
                AgentStartRequest {
                    computer_mode: pending
                        .messages
                        .iter()
                        .rev()
                        .find(|message| message.destination == AgentInputLane::NextTurn)
                        .and_then(|message| message.computer_mode),
                    session_id: id,
                    model_profile_id: profile,
                    text: first.text.clone(),
                    mode: AgentTaskMode::Normal,
                    goal_budget: None,
                    explicit_backend_id: None,
                    skill_ids: Vec::new(),
                    // The turn takes in every queued message; the newest one's level is
                    // the user's latest choice.
                    reasoning_effort: pending
                        .messages
                        .iter()
                        .filter(|m| m.destination == AgentInputLane::NextTurn)
                        .filter_map(|m| m.reasoning_effort)
                        .next_back(),
                    speed_mode: super::context::preparation::speed::queued(&pending.messages),
                    attachments: Vec::new(),
                    references: Vec::new(),
                },
                Some(pending),
                None,
            )
            .await;
        match result {
            Ok(_) => Ok(()),
            Err(ref error) if super::team::is_control_pause(error) => Ok(()),
            // Another authenticated input can win the same start transaction.
            // It must not cause automatic replay or discard the remaining input.
            Err(_) => {
                let active = self
                    .store
                    .read(StoreStep::operation("agent.inbox.winner_check"), move |db| {
                        Ok(session::load(db, id)?.active_turn.is_some())
                    })
                    .await
                    .unwrap_or(false);
                if active { Ok(()) } else { result.map(|_| ()) }
            }
        }
    }

    pub(super) async fn schedule_inbox(self: &Arc<Self>, id: SessionId) -> anyhow::Result<()> {
        if let Err(error) = self.drain_inbox(id).await {
            let reason = pause_reason(&error);
            // The queue's own pause fact is a run-local diagnostic of the session's scheduling
            // step: it is recorded on the session's queue, never as a store-wide fault.
            self.store
                .write(StoreStep::operation("agent.inbox.pause"), move |journal| {
                    journal.database.unit_of_work(|tx| {
                        inbox::pause_with_reason(tx, id, Some(reason), UtcTimestamp::now())
                    })
                })
                .await?;
        }
        self.kick_peer(id);
        Ok(())
    }
}

/// Why the queue stopped, as it is kept for the user: the first line of the cause that says it in
/// a sentence of Chinese (a Hook's refusal, a missing attachment), else the error as it is, whose
/// code the conversation page words.
fn pause_reason(error: &anyhow::Error) -> String {
    error
        .chain()
        .map(ToString::to_string)
        .find(|text| text.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)))
        .and_then(|text| text.lines().next().map(str::to_owned))
        .unwrap_or_else(|| error.to_string())
}

#[cfg(test)]
mod pause_tests {
    use super::pause_reason;

    #[test]
    fn the_pause_keeps_the_causes_own_sentence() {
        let worded = anyhow::anyhow!("hooks.message_blocked: Hook 审核 没有接收这条消息：含有密码")
            .context("agent.inbox.start");
        assert_eq!(
            pause_reason(&worded),
            "hooks.message_blocked: Hook 审核 没有接收这条消息：含有密码"
        );
        assert_eq!(
            pause_reason(&anyhow::anyhow!("agent.model_binding_required")),
            "agent.model_binding_required"
        );
    }
}
