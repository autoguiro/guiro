//! Linux provider for hangui: the `a11y` rung of the source ladder (D1).
//!
//! Empty on every other OS, so `cargo test --workspace` still builds the
//! workspace on Windows and macOS; the platform code lives behind
//! `cfg(target_os = "linux")` (D2).
#![cfg(target_os = "linux")]

mod a11y;
mod act;
mod bus;
mod doctor;
mod events;
mod map;
mod node;
mod provider;
mod x11;

pub use a11y::{enable as enable_accessibility, status as accessibility_status};
pub use doctor::checks as doctor;
pub use provider::AtSpiProvider;
