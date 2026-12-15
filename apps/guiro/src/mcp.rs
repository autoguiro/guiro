//! `guiro mcp` (batch 08): the MCP session over the platform host.

use std::path::PathBuf;

use guiro_core::Result;
use guiro_mcp::{Session, serve_stdio};

use crate::host::PlatformHost;

/// `guiro mcp` serves until the client closes stdin. Nothing else may write
/// to stdout: it is the protocol.
pub fn serve(fixture: Option<PathBuf>, read_only: bool, out_dirs: Vec<PathBuf>) -> Result<()> {
    let session = Session::new(Box::new(PlatformHost::new(fixture))).with_out_dirs(out_dirs);
    serve_stdio(session, read_only)
}
