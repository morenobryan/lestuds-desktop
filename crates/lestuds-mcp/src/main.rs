//! The `lestuds-mcp` stdio server.

use std::io::{self, Write as _};
use std::process::ExitCode;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // stderr only: stdout is the JSON-RPC transport.
            let _ = writeln!(io::stderr(), "lestuds-mcp: {error}");
            ExitCode::from(1)
        }
    }
}

fn run() -> Result<(), lestuds_mcp::ServeError> {
    let home = lestuds_store::paths::resolve_home()?;
    lestuds_mcp::serve_home(&home)
}
