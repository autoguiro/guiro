//! The `probe` rung of the source ladder (architecture.md «Зонды»): a probe
//! library inside the application's process serves its object tree over a
//! local socket (contracts.md §9); this crate finds which toolkit and version
//! an executable uses, picks the probe build for it, starts the application
//! with the probe (`hangui launch`) and turns the probe's answers into the
//! nodes of §1 behind the `Provider` of §8.
//!
//! The protocol client, the role mapping and the ELF reader are plain Rust
//! and build everywhere, so `cargo test` covers them on every OS against
//! recorded probe answers; sockets, `/proc` and `LD_PRELOAD` are Linux-only.

mod builds;
mod detect;
mod doctor;
mod elf;
#[cfg(target_os = "linux")]
mod launch;
mod map;
mod protocol;
mod provider;
#[cfg(target_os = "windows")]
mod pipe;
#[cfg(unix)]
mod socket;

pub use builds::{ProbeBuild, find_build, probe_dirs};
pub use detect::{Detected, QtInfo, detect_qt};
pub use doctor::checks as doctor;
pub use elf::{DynamicInfo, read_dynamic};
#[cfg(target_os = "linux")]
pub use launch::{Launched, ProbeChoice, launch, launch_in};
pub use map::{native_role_name, role_for};
pub use protocol::{Hello, Transport};
pub use provider::ProbeProvider;
