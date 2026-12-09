//! Windows provider of hangui: UI Automation (`CUIAutomation8` on a COM MTA
//! thread) for the tree, hit-test, focus and events (batch 11). Actions,
//! input and capture arrive with batch 12.
//!
//! The ControlType → §2 table (`map`) is plain data and builds on every OS,
//! so its tests run on Linux too.

// Only the tests use it off Windows.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
mod map;

#[cfg(target_os = "windows")]
mod com;
#[cfg(target_os = "windows")]
mod doctor;
#[cfg(target_os = "windows")]
mod events;
#[cfg(target_os = "windows")]
pub mod lifecycle;
#[cfg(target_os = "windows")]
mod process;
#[cfg(target_os = "windows")]
mod provider;
#[cfg(target_os = "windows")]
mod uia;

#[cfg(target_os = "windows")]
pub use doctor::checks as doctor;
#[cfg(target_os = "windows")]
pub use provider::UiaProvider;
