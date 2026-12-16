//! `guiro serve` (batch 16, D14): the local HTTP API of contracts.md §10.
//! The SDKs (17–20) are thin clients of it; the CLI stays for one-off calls.

pub mod config;
mod server;
mod service;

pub use server::{DEFAULT_PORT, FEATURES, Options, serve, state_dir, status_of};
pub use service::{Reply, Service, Video};
