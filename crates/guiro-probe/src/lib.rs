//! The `probe` rung of the source ladder (architecture.md «Зонды»): a probe
//! library inside the application's process serves its object tree over a
//! local socket (contracts.md §9); this crate finds which toolkit and version
//! an executable uses, picks the probe build for it, starts the application
//! with the probe (`guiro launch`) and turns the probe's answers into the
//! nodes of §1 behind the `Provider` of §8.
//!
//! The protocol client, the role mapping and the ELF reader are plain Rust
//! and build everywhere, so `cargo test` covers them on every OS against
//! recorded probe answers; sockets and the preload variable are Unix (`LD_PRELOAD` on Linux,
//! `DYLD_INSERT_LIBRARIES` on macOS, batch 14), `/proc` Linux-only,
//! named pipes and the injection into a suspended process Windows-only
//! (batch 12).

mod builds;
mod detect;
mod doctor;
mod elf;
mod embedded;
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod launch;
#[cfg(target_os = "windows")]
mod launch_win;
mod macho;
mod map;
mod pe;
#[cfg(target_os = "windows")]
mod pipe;
mod protocol;
mod provider;
#[cfg(unix)]
mod socket;
#[cfg_attr(
    not(any(target_os = "linux", target_os = "windows", target_os = "macos")),
    allow(dead_code)
)]
mod start;

pub use builds::{ProbeBuild, cache_dir, find_build, probe_dirs};
pub use detect::{Detected, QtInfo, detect_qt, injection_blocker};
pub use doctor::checks as doctor;
pub use elf::{DynamicInfo, read_dynamic};
pub use embedded::{Embedded, probes as embedded_probes, unpack as unpack_probes};
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use launch::{launch, launch_in};
#[cfg(target_os = "windows")]
pub use launch_win::{launch, launch_in};
pub use macho::{MachInfo, read_macho};
pub use map::{native_role_name, role_for};
pub use pe::{PeInfo, read_pe};
pub use protocol::{Hello, Transport};
pub use provider::{Connector, ProbeProvider};
pub use start::{Launched, ProbeChoice};
