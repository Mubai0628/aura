use super::*;
use aura_memory::recall::{ASSOCIATION_RECENT_ROUNDS, association_query};
use aura_persistence_v2::{agent::rounds::recall_round_openings, retrieval::QUERY_CHARACTER_LIMIT};

impl AgentApplication {
    pub(super) async fn contextual_query(
        &self,
        turn: &TurnTask,
        input: &ContextPreparationInput,
        state: &Value,
        latest: Option<&str>,
    ) -> String {
        let calls = super::super::agents::recent_calls(&input.recent_history_items);
        let (workspace, session, root) =
            (turn.workspace_id, turn.session_id, turn.root_user_event_id);
        let has_goal = turn.mode == AgentTaskMode::Goal;
        let context = self
            .store
            .read(StoreStep::run(turn.agent_run_id, "agent.recall.query"), move |db| {
                let paths = tool::execution::workspace_paths(db, workspace, &calls)?;
                let goal = has_goal
                    .then(|| session::user_message_prefix(db, session, root, QUERY_CHARACTER_LIMIT))
                    .transpose()?;
                let recent = recall_round_openings(db, session, ASSOCIATION_RECENT_ROUNDS)?;
                Ok((paths, goal, recent))
            })
            .await;
        let (paths, goal, recent) = match context {
            Ok(parts) => parts,
            Err(_) => {
                append_core_log("memory.recall_query_incomplete", json!({"session_id": session}));
                (Vec::new(), None, Vec::new())
            }
        };
        let files = paths
            .iter()
            .filter(|path| !path.is_root())
            .filter_map(|path| path.as_str().rsplit('/').next());
        let plan = &state["related_source"]["plan"];
        let task = files
            .chain(goal.as_deref())
            .chain(plan["original_user_goal"].as_str())
            .chain(strings(&plan["plan"]["steps"], |step| step["description"].as_str()))
            .chain(strings(&state["todo"]["items"], |item| {
                matches!(item["status"].as_str(), Some("in_progress" | "pending" | "blocked"))
                    .then(|| item["title"].as_str())
                    .flatten()
            }));
        association_query(latest, task, recent.iter().map(String::as_str))
    }
}

fn strings(value: &Value, field: impl Fn(&Value) -> Option<&str>) -> impl Iterator<Item = &str> {
    value.as_array().into_iter().flatten().filter_map(field)
}
