//! Core keeps the Agent application's integration tests and wires its work after startup.
//! Both use this module's imports.
// Declared before the imports, as in the moved module: a test file's own glob import of a name
// these imports also provide stays the binding that file uses.
#[cfg(test)]
mod tests;
pub(crate) use aura_agent_application::agent_application::*;
#[cfg(test)]
use aura_agent_domain::*;
#[cfg(test)]
use aura_core_broker::agent_store::StoreStep;
#[cfg(test)]
use aura_domain_common::*;
#[cfg(test)]
use aura_model_domain::*;
#[cfg(test)]
use aura_projection_contract::AgentSessionProjection;
#[cfg(test)]
use std::sync::{Arc, Mutex};

pub(crate) mod startup {
    /// Work deferred to Ready. A continuation waits for a configuration repair, as a message would.
    pub(crate) fn after_startup(state: &crate::RuntimeState) {
        let crate::StartupMode::Ready(services) = &state.startup_mode else { return };
        services.persistence.schedule_retired_projections_cleanup();
        services.broker.start_model_payload_conversion();
        if let Some(cause) = state.options.continue_after
            && let Ok(agent) = services.agent()
            && services.agent_capability_available()
        {
            agent.continue_after_restart_once(cause);
        }
    }
}

#[cfg(test)]
mod context {
    use super::*;
    pub(crate) use aura_agent_application::agent_application::context::sources::history_fragment;
    pub(crate) use aura_agent_application::agent_application::context::*;
    use aura_context_runtime::*;
    use aura_persistence_core::artifact;

    mod preparation {
        use super::*;

        pub(super) mod screenshots {
            use super::*;
            pub(crate) use aura_agent_application::agent_application::context::preparation::screenshots::*;
            use aura_tool_contract::{
                ModelVisibleToolResultOutcomeV1, ModelVisibleToolSuccessPayloadV1,
            };
            // The tests file sits beside the moved module's old file, `context/`.
            #[path = "../../screenshots_tests.rs"]
            mod tests;
        }
    }
}
