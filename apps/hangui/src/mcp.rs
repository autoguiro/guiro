//! `hangui mcp` (batch 08): the MCP session over the platform host.

use std::path::PathBuf;

use hangui_core::Result;
use hangui_mcp::{Session, serve_stdio};

use crate::host::PlatformHost;

/// `hangui mcp` serves until the client closes stdin. Nothing else may write
/// to stdout: it is the protocol.
pub fn serve(fixture: Option<PathBuf>) -> Result<()> {
    serve_stdio(Session::new(Box::new(PlatformHost { fixture })))
}
