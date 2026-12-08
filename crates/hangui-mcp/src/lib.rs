//! `hangui mcp` (batch 08, D11): the map and control of any GUI as MCP tools
//! for an AI agent (contracts.md §7), over stdio.

mod server;
mod session;

pub use server::{INSTRUCTIONS, Server, serve_stdio};
pub use session::{
    ActArgs, ClickAtArgs, DoctorArgs, FindArgs, Host, LaunchArgs, Launched, PressKeyArgs, RefArgs,
    Reply, SNAPSHOT_BUDGET, ScreenshotArgs, Session, SnapshotArgs, TargetArgs, TypeTextArgs,
    WaitForArgs,
};
