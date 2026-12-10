//! macOS provider of hangui: the Accessibility API (AX) for the tree,
//! hit-test, focus and events (batch 13). Actions, input and capture arrive
//! with batch 14.
//!
//! The AX → contracts table (`map`) is plain data and builds on every OS, so
//! its tests run on Linux and Windows too.

// Only the tests use it off macOS.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod map;

#[cfg(target_os = "macos")]
mod apps;
#[cfg(target_os = "macos")]
mod ax;
#[cfg(target_os = "macos")]
mod doctor;
#[cfg(target_os = "macos")]
mod events;
#[cfg(target_os = "macos")]
mod provider;

#[cfg(target_os = "macos")]
pub use doctor::{checks as doctor, request as request_accessibility};
#[cfg(target_os = "macos")]
pub use provider::AxProvider;
