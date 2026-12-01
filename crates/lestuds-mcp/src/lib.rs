//! The lestuds MCP server: JSON-RPC 2.0 over stdio, proxying the loopback API.
//!
//! The server reads `config.json` and the bearer token from the lestuds data
//! directory, so an MCP client only needs to set `LESTUDS_HOME` when it differs
//! from the platform default. Tools are read/propose by default; accepting or
//! dismissing review decisions requires `allow_review_actions = true`.
//!
//! Stdout carries protocol responses only. Errors are written to stderr by the
//! binary, and neither the token nor a logged request contains credentials.

#![forbid(unsafe_code)]

use std::io::{self, BufRead, Write};
use std::path::Path;

use lestuds_store::{
    config::{self, ConfigError},
    paths::HomeError,
};

pub mod client;
pub mod jsonrpc;
pub mod server;
pub mod tools;

use client::ApiClient;
use server::McpServer;
use tools::ToolRegistry;

/// Startup failures for the stdio server.
#[derive(Debug, thiserror::Error)]
pub enum ServeError {
    /// The data directory could not be resolved.
    #[error(transparent)]
    Home(#[from] HomeError),
    /// The configuration or token file could not be loaded.
    #[error(transparent)]
    Config(#[from] ConfigError),
    /// Reading or writing the stdio transport failed.
    #[error("stdio: {0}")]
    Io(#[from] io::Error),
}

/// Serve stdio MCP requests using configuration and the token from `home`.
///
/// # Errors
///
/// Returns [`ServeError`] when the configuration/token cannot be loaded or
/// the stdio transport fails.
pub fn serve_home(home: &Path) -> Result<(), ServeError> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    serve_home_with(home, stdin.lock(), stdout.lock())
}

/// The reader/writer form of [`serve_home`], used by tests.
///
/// # Errors
///
/// Returns [`ServeError`] when the configuration/token cannot be loaded or
/// the supplied transport fails.
pub fn serve_home_with<R: BufRead, W: Write>(
    home: &Path,
    reader: R,
    writer: W,
) -> Result<(), ServeError> {
    let (config, token) = config::init(home)?;
    let client = ApiClient::new(format!("http://127.0.0.1:{}", config.port), token);
    let registry = ToolRegistry::new(client, config.allow_review_actions);
    McpServer::new(registry).serve(reader, writer)?;
    Ok(())
}
