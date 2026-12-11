//! The CDP rung of the source ladder (architecture.md, batch 10): Chromium and
//! Electron applications read and driven through the Chrome DevTools
//! Protocol. Their accessibility tree over AT-SPI is often only a window
//! frame; over CDP it is the renderer's own tree (`Accessibility.getFullAXTree`),
//! and actions go through `DOM`/`Runtime`/`Input` inside the browser, with no
//! OS input and no portal.
//!
//! `hangui launch --cdp` starts the application with
//! `--remote-debugging-port=0` and records the port it chose
//! ([`registry`]); [`CdpProvider`] reads every recorded application.

mod conn;
mod doctor;
mod keys;
mod launch;
mod map;
mod provider;
pub mod registry;

pub use doctor::{doctor, is_chromium};
pub use launch::{Launched, launch};
pub use provider::CdpProvider;
pub use registry::Endpoint;
