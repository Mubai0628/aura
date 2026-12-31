use super::*;
use aura_memory::recall::{ASSOCIATION_RECENT_ROUNDS, DeliveryFocus, association_query};
use aura_persistence_v2::{agent::rounds::recall_round_openings, retrieval::QUERY_CHARACTER_LIMIT};

impl AgentApplication {
    pub(super) async fn contextual_query(
        &self,
        turn: &TurnTask,
        input: &ContextPreparationInput,
        state: &Value,
        latest: Option<&str>,
    ) -> (String, DeliveryFocus, bool) {
        let calls = super::super::agents::recent_calls(&input.recent_history_items);
        let (workspace, session, root) =
            (turn.workspace_id, turn.session_id, turn.root_user_event_id);
        let has_goal = turn.mode == AgentTaskMode::Goal;
        let context = self
            .store
            .read(StoreStep::run(turn.agent_run_id, "agent.recall.query"), move |db| {
                let paths = tool::execution::workspace_paths(db, workspace, &calls)?;
                let signals = tool::execution::recent_call_signals(db, &calls)?;
                let goal = has_goal
                    .then(|| session::user_message_prefix(db, session, root, QUERY_CHARACTER_LIMIT))
                    .transpose()?;
                let recent = recall_round_openings(db, session, ASSOCIATION_RECENT_ROUNDS)?;
                Ok((paths, signals, goal, recent))
            })
            .await;
        let (paths, signals, goal, recent) = match context {
            Ok(parts) => parts,
            Err(_) => {
                append_core_log("memory.recall_query_incomplete", json!({"session_id": session}));
                (Vec::new(), tool::execution::RecentCallSignals::default(), None, Vec::new())
            }
        };
        let files = task_files(&paths);
        let plan = &state["related_source"]["plan"];
        let task = files
            .chain(signals.command_terms.iter().map(String::as_str))
            .chain(signals.failure_terms.iter().map(String::as_str))
            .chain(goal.as_deref())
            .chain(plan["original_user_goal"].as_str())
            .chain(strings(&plan["plan"]["steps"], |step| step["description"].as_str()))
            .chain(strings(&state["todo"]["items"], |item| {
                matches!(item["status"].as_str(), Some("in_progress" | "pending" | "blocked"))
                    .then(|| item["title"].as_str())
                    .flatten()
            }))
            .collect::<Vec<_>>();
        let focus = DeliveryFocus::current(latest, task.iter().copied());
        (
            association_query(latest, task, recent.iter().map(String::as_str)),
            focus,
            signals.has_command_or_failure,
        )
    }
}

fn task_files(paths: &[aura_domain_common::WorkspacePath]) -> impl Iterator<Item = &str> {
    // A lookup of a note should not supply search terms for the next lookup.
    // User text and actual project deliverables still participate normally.
    paths
        .iter()
        .filter(|path| !path.is_root() && !aura_memory::VaultRoots::is_project_entry(path))
        .filter_map(|path| path.as_str().rsplit('/').next())
}

fn strings(value: &Value, field: impl Fn(&Value) -> Option<&str>) -> impl Iterator<Item = &str> {
    value.as_array().into_iter().flatten().filter_map(field)
}

#[test]
fn opening_a_vault_note_does_not_change_the_inferred_work_files() {
    let paths = [
        ".",
        ".memories",
        ".memories/rules/old.md",
        ".Memories\\facts\\ignore.md",
        "src/report.rs",
        ".memories-export/manual.md",
    ]
    .map(|s| aura_domain_common::WorkspacePath::parse(s).expect("valid path"));
    assert_eq!(task_files(&paths).collect::<Vec<_>>(), ["report.rs", "manual.md"]);
}
