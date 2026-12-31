//! Tests with a time budget. Beside the parallel load of the other tests they measure that load
//! as much as the code: Core's PowerShell return time, 1.2 s alone on the development machine,
//! reached 1.5 s beside the rest of the Core tests. They run after every other test of the run has
//! ended, one at a time, with their budgets unchanged.
use super::artifacts::{Kind, Program};
use anyhow::{Context, Result};
use std::path::Path;

pub(super) struct Alone {
    pub(super) package: &'static str,
    pub(super) kind: Kind,
    /// The test's full name, as `--exact` takes it.
    pub(super) test: &'static str,
}

pub(super) const ALONE: &[Alone] = &[
    Alone {
        package: "aura-memory-canvas-core",
        kind: Kind::Lib,
        test: "probes::measure_projection_at_1000_10000_20000",
    },
    Alone {
        package: "aura-agent-application",
        kind: Kind::Lib,
        test: "agent_application::context::preparation::stable_layers::tests::\
               measure_personal_and_standing_layers_at_two_vault_sizes",
    },
    Alone {
        package: "aura-core",
        kind: Kind::Lib,
        test: "agent_application::tests::completion::memory_association::budget_timing::\
               measure_tight_association_step_preparation",
    },
    Alone {
        package: "aura-memory",
        kind: Kind::Lib,
        test: "canvas_performance::measure_native_association_publication",
    },
    Alone {
        package: "aura-core",
        kind: Kind::Lib,
        test: "agent_application::tests::completion::memory_recall_failure::\
               a_locked_vault_read_recovers_on_the_same_user_input",
    },
    Alone {
        package: "aura-core",
        kind: Kind::Lib,
        test: "agent_execution::tests::s08::performance::\
               s08_real_core_shell_return_times_include_authority_and_durable_results",
    },
    // A Git read stopped on its timeout or cancel ends within 5 s; beside the real terminals
    // of the same program it took longer.
    Alone {
        package: "aura-backend-windows-user",
        kind: Kind::Test,
        test: "git_detection::\
               single_process_read_timeout_and_cancel_are_confirmed_without_starting_children",
    },
    Alone {
        package: "aura-memory",
        kind: Kind::Test,
        test: "recall_failures::a_locked_cache_fails_the_recall_within_its_short_wait",
    },
    Alone {
        package: "aura-memory",
        kind: Kind::Test,
        test: "performance_baseline::measure_vault_operations_1000",
    },
    Alone {
        package: "aura-memory",
        kind: Kind::Test,
        test: "performance_baseline::measure_vault_operations_10000",
    },
    Alone {
        package: "aura-memory",
        kind: Kind::Test,
        test: "performance_baseline::measure_full_rank_fallback_and_common_terms",
    },
    Alone {
        package: "aura-memory",
        kind: Kind::Test,
        test: "large_vault_perf::large_vault_2500_notes_dense_graph_indexes_and_latency",
    },
    Alone {
        package: "aura-memory",
        kind: Kind::Test,
        test: "performance_long_queries::measure_long_instructions_on_10000_notes",
    },
    Alone {
        package: "aura-memory",
        kind: Kind::Test,
        test: "performance_long_queries::measure_contextual_recall_on_10000_notes",
    },
    Alone {
        package: "aura-memory",
        kind: Kind::Test,
        test: "performance_search_phases::profile_search_stages",
    },
    Alone {
        package: "aura-memory",
        kind: Kind::Test,
        test: "performance_after_write::profile_recall_after_a_vault_write",
    },
    Alone {
        package: "aura-memory",
        kind: Kind::Test,
        test: "performance_semantic::measure_hybrid_vector_pipeline_at_vault_capacity",
    },
    Alone {
        package: "aura-memory",
        kind: Kind::Test,
        test: "recall_evaluation::local_runtime::timing::measure_local_embeddings_at_vault_capacity",
    },
    Alone {
        package: "aura-memory",
        kind: Kind::Test,
        test: "recall_evaluation::local_runtime::quality::calibrate_local_profiles_from_development_only",
    },
    Alone {
        package: "aura-memory",
        kind: Kind::Test,
        test: "recall_evaluation::local_runtime::quality::evaluate_committed_local_profile_on_holdout",
    },
];

const RELEASE_PROBE: &str = "canvas::stream::place_tests::performance::saves_forty_positions_in_a_large_canvas_within_fifty_ms";

/// Build only the registered release probe's program. It does not share the debug test budget.
pub(super) fn run_release_probe(root: &Path, name: &str) -> Result<()> {
    anyhow::ensure!(name == RELEASE_PROBE, "unregistered release probe: {name}");
    super::space::ensure(root)?;
    let temp = super::RunTemp::create()?;
    let environment = temp.environment()?;
    let environment: Vec<_> =
        environment.iter().map(|(name, value)| (*name, value.as_os_str())).collect();
    crate::process::run_with_env(
        root,
        "cargo",
        &[
            "test",
            "--release",
            "--locked",
            "-p",
            "aura-memory",
            "--lib",
            "--all-features",
            "--",
            name,
            "--exact",
            "--ignored",
            "--test-threads=1",
            "--nocapture",
        ],
        &environment,
    )
    .context("release probe failed")
}

/// The budgeted tests among the selected programs, with the program each one is in.
pub(super) fn in_selection<'a>(selected: &[&'a Program]) -> Vec<(&'a Program, &'static str)> {
    ALONE
        .iter()
        .filter_map(|alone| {
            selected
                .iter()
                .find(|program| program.package == alone.package && program.kind == alone.kind)
                .map(|program| (*program, alone.test))
        })
        .collect()
}

/// Leaves the budgeted tests out of the parallel run. Libtest matches skip patterns by substring.
pub(super) fn skip_arguments(alone: &[(&Program, &'static str)]) -> Vec<String> {
    alone.iter().flat_map(|(_, test)| ["--skip".to_owned(), (*test).to_owned()]).collect()
}

/// Runs one budgeted test by itself.
pub(super) fn run_arguments(test: &str) -> Vec<String> {
    [test, "--exact", "--test-threads=1"].map(str::to_owned).to_vec()
}
