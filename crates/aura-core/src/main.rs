#![forbid(unsafe_code)]

use std::{env, process::ExitCode};

#[tokio::main]
async fn main() -> ExitCode {
    // Answered without starting Core: CLI queries, store checks, data moves, or recycle helper.
    let (arguments, mut out) = (env::args().collect::<Vec<String>>(), std::io::stdout());
    let answered = aura_core_base::options::version_or_help(&arguments, &mut out)
        .or_else(|| aura_store_maintenance::command(&arguments, &mut out))
        .or_else(|| aura_data_location::command(&arguments, &mut out))
        .or_else(|| aura_core_base::recycle::command(&arguments, &mut out))
        .or_else(|| {
            aura_data_move::command(&arguments, &mut out, &aura_store_maintenance::check_stores)
        });
    if let Some(code) = answered {
        return ExitCode::from(code);
    }
    match aura_core::CoreOptions::parse(env::args()) {
        Ok(options) => {
            #[cfg(feature = "acceptance-barrier")]
            aura_core_base::acceptance_barrier::announce_startup();
            aura_core_base::recycle::enable_isolated_helper();
            match aura_core::run_core(options).await {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("Aura Core failed: {error:#}");
                    ExitCode::from(1)
                }
            }
        }
        Err(error) => {
            eprintln!("Aura Core argument error: {error:#}");
            ExitCode::from(2)
        }
    }
}
