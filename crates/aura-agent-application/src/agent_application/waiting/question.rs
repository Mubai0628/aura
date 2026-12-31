use super::super::*;
use aura_persistence_core::PersistenceCoreError;
use aura_persistence_v2::agent::query;

fn ensure_waiting(
    projection: &AgentRunProjection,
    input: &AgentQueryAnswerRequest,
) -> anyhow::Result<()> {
    let question = projection.pending_query.as_ref().ok_or_else(|| {
        anyhow::anyhow!("agent.query_missing: 当前没有待回答的问题，请查看最新进度。")
    })?;
    anyhow::ensure!(
        question.query_id == input.query_id
            && question.revision == input.expected_revision
            && question.state == UserQueryState::Pending
            && projection.run.state == (AgentRunState::AwaitingQuery { query_id: input.query_id })
            && projection.turn.state == (TurnTaskState::AwaitingQuery { query_id: input.query_id })
            && !projection.cancellation_requested
            && projection.pending_query_deadline_at.is_none_or(|at| at > UtcTimestamp::now()),
        "agent.query_changed: 问题已结束或更新，这次回答没有送达。请查看最新的问题。"
    );
    Ok(())
}

impl AgentApplication {
    pub async fn answer(
        self: &Arc<Self>,
        command: CommandInvocationId,
        input: AgentQueryAnswerRequest,
    ) -> anyhow::Result<AgentRunProjection> {
        let deadline = Self::stop_deadline();
        let request =
            AgentRunRequest { session_id: input.session_id, agent_run_id: input.agent_run_id };
        let current = self.status(&request).await?;
        let answered_input = input.clone();
        let answered = self
            .store
            .read(StoreStep::operation("agent.query.answered"), move |db| {
                query::answered(db, command, &answered_input)
            })
            .await?;
        if answered {
            return Ok(self.status(&request).await?);
        }
        // Consult the invocation receipt before rejecting a replay of the answer that ended it.
        ensure_waiting(&current, &input)?;
        self.idle_within(input.agent_run_id, deadline).await?;
        for answer in &input.answers {
            if let QueryAnswerValue::FileOrDirectory { file_reference_id } = answer.value {
                anyhow::ensure!(
                    self.execution
                        .persistence
                        .resolve_file_reference(input.session_id, file_reference_id)?
                        .is_some(),
                    "agent.query_file_scope"
                );
            }
        }
        let stored = input.clone();
        let written = self
            .store
            .write(StoreStep::operation("agent.query.answer"), move |journal| {
                journal
                    .database
                    .unit_of_work(|tx| query::answer(tx, command, &stored, UtcTimestamp::now()))
            })
            .await;
        if matches!(written, Err(StoreError::Failed { error: PersistenceCoreError::Conflict, .. }))
        {
            // A timer or another window can win between the projection and the transaction.
            // Preserve the store error if the original question is still open.
            ensure_waiting(&self.status(&request).await?, &input)?;
        }
        written?;
        self.launch(input.agent_run_id)?;
        Ok(self.status(&request).await?)
    }

    /// The user touched the waiting question (clicked it, chose, typed), so
    /// its countdown starts again. The run's timer reads the later deadline when it next wakes.
    pub async fn touch_query(
        self: &Arc<Self>,
        input: AgentQueryTouchRequest,
    ) -> anyhow::Result<AgentQueryTouchView> {
        let deadline_at = self
            .update_human_wait(AgentWaitActivityRequest {
                session_id: input.session_id,
                target: AgentWaitTarget::Query {
                    agent_run_id: input.agent_run_id,
                    query_id: input.query_id,
                },
                viewer: "query-touch".into(),
                activity: AgentWaitActivity::Touch,
            })
            .await?
            .deadline_at;
        Ok(AgentQueryTouchView { query_id: input.query_id, deadline_at })
    }
}
