pub mod action;
pub mod agent_hooks;
pub mod agents;
pub mod audit;
pub mod config;
pub mod doctor;
pub mod filter;
pub mod hook;
pub mod install;
pub mod llm;
pub mod mcp;
pub mod native;
pub mod rewrite;
pub mod rules;
pub mod scan;
pub mod serve;
pub mod shim;
pub mod util;

/// Version string for --version and state.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
