//! Slave's core: it runs coding agents (their own command line programs), turns what they say into
//! one shape, and lets nothing be written or run before the user says yes.

pub mod agent;
pub mod api;
mod commands;
pub mod config;
pub mod connections;
mod diff;
pub mod exercises;
mod handover;
pub mod local;
mod lock;
mod model;
pub mod rules;
pub mod runtime;
pub mod schedule;
pub mod store;
pub mod teams;
pub mod types;
pub mod watch;

/// Becomes one of Slave's own helper programs when this process was started as one. Called first
/// in every `main`.
pub fn run_if_asked() {
    local::run_if_asked();
    runtime::team::run_if_asked();
}
