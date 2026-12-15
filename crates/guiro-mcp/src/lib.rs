//! `guiro mcp` (batch 08, D11): the map and control of any GUI as MCP tools
//! for an AI agent (contracts.md §7), over stdio.

mod server;
mod session;

pub use server::{INSTRUCTIONS, Server, UNTRUSTED, serve_stdio};
// The platform seam is shared with the HTTP API (batch 16): it lives in core.
pub use guiro_core::{Host, LaunchRequest, Launched};
pub use session::{
    ActArgs, ClickAtArgs, CloseArgs, DoctorArgs, FindArgs, LaunchArgs, PressKeyArgs, RefArgs,
    Reply, SNAPSHOT_BUDGET, ScreenshotArgs, Session, SnapshotArgs, StartRecordingArgs,
    StopRecordingArgs, TargetArgs, TypeTextArgs, WaitForArgs,
};
