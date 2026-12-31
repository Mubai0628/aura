//! Desktop IPC routes for session-scoped Working Task Briefs.
use super::*;

impl AgentApplication {
    pub async fn task_brief_route(
        &self,
        method: &str,
        invocation: Option<CommandInvocationId>,
        params: &serde_json::Value,
    ) -> anyhow::Result<Option<serde_json::Value>> {
        match method {
            "agent.task_brief.list" => {
                let input: AgentTaskBriefListRequest = serde_json::from_value(params.clone())?;
                Ok(Some(serde_json::to_value(self.list_task_brief(input).await?)?))
            }
            "agent.task_brief.boundary" => {
                let _ =
                    invocation.ok_or_else(|| anyhow::anyhow!("missing command_invocation_id"))?;
                let input: AgentTaskBriefBoundaryRequest = serde_json::from_value(params.clone())?;
                Ok(Some(serde_json::to_value(self.start_task_boundary(input).await?)?))
            }
            "agent.task_brief.reopen" => {
                let _ =
                    invocation.ok_or_else(|| anyhow::anyhow!("missing command_invocation_id"))?;
                let input: AgentTaskBriefReopenRequest = serde_json::from_value(params.clone())?;
                Ok(Some(serde_json::to_value(self.reopen_task_brief(input).await?)?))
            }
            _ => Ok(None),
        }
    }

    pub async fn list_task_brief(
        &self,
        input: AgentTaskBriefListRequest,
    ) -> anyhow::Result<AgentTaskBriefSessionView> {
        Ok(self
            .store
            .read(StoreStep::operation("agent.task_brief.list"), move |db| {
                aura_persistence_v2::agent::task_brief::session_view(db, input.session_id)
            })
            .await?)
    }

    pub async fn start_task_boundary(
        &self,
        input: AgentTaskBriefBoundaryRequest,
    ) -> anyhow::Result<AgentTaskBriefSessionView> {
        Ok(self
            .store
            .write(StoreStep::operation("agent.task_brief.boundary"), move |journal| {
                journal.database.unit_of_work(|tx| {
                    aura_persistence_v2::agent::task_brief::user_start_new_boundary(
                        tx,
                        input.session_id,
                        input,
                        UtcTimestamp::now(),
                    )
                })
            })
            .await?)
    }

    pub async fn reopen_task_brief(
        &self,
        input: AgentTaskBriefReopenRequest,
    ) -> anyhow::Result<AgentTaskBriefSessionView> {
        Ok(self
            .store
            .write(StoreStep::operation("agent.task_brief.reopen"), move |journal| {
                journal.database.unit_of_work(|tx| {
                    aura_persistence_v2::agent::task_brief::user_reopen(
                        tx,
                        input.session_id,
                        input,
                        UtcTimestamp::now(),
                    )
                })
            })
            .await?)
    }
}
