//! Linux provider for guiro: the `a11y` rung of the source ladder (D1).
//!
//! Empty on every other OS, so `cargo test --workspace` still builds the
//! workspace on Windows and macOS; the platform code lives behind
//! `cfg(target_os = "linux")` (D2).
#![cfg(target_os = "linux")]

mod a11y;
mod act;
mod bus;
mod capture;
mod desktop;
mod doctor;
mod events;
mod keysym;
mod map;
mod node;
mod pages;
mod pipewire;
mod portal;
mod provider;
mod rescale;
mod scale;
mod screen;
mod x11;
mod xtest;

pub use a11y::{enable as enable_accessibility, status as accessibility_status};
pub use desktop::Desktop;
pub use doctor::checks as doctor;
pub use provider::AtSpiProvider;
pub use rescale::{Boxes, in_screen_units};
pub use screen::{TopWindow, capture_window, in_front, input_backend, send_input, top_windows};

/// The OS provider. When the accessibility bus cannot be reached and the
/// command needs no tree (`click --at`, `key`, `type`, `screenshot --app`),
/// a [`Desktop`] still sends input and captures pixels — kesl-gui has no
/// tree at all (batch 00).
///
/// # Errors
/// The bus error (§6 `permission_denied` with a `fix`) when a tree is needed.
pub fn connect(needs_tree: bool) -> guiro_core::Result<Box<dyn guiro_core::Provider>> {
    match AtSpiProvider::connect() {
        Ok(provider) => Ok(Box::new(provider)),
        Err(err) if !needs_tree => Ok(Box::new(Desktop::new(err))),
        Err(err) => Err(err),
    }
}
