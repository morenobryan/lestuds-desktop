//! The loopback HTTP API's wire contract, shared by the server, the CLI and MCP.
//!
//! [`dto`] holds the JSON request and response payloads, [`error`] the stable error
//! envelope, and (behind the default-on `client` feature) [`client`] a small blocking
//! `ureq` client that carries the bearer token and maps non-2xx responses to the
//! envelope. The crate depends only on `lestuds-core` so it never pulls the store.

#[cfg(feature = "client")]
pub mod client;
pub mod dto;
pub mod error;

#[cfg(feature = "client")]
pub use client::Client;
pub use dto::*;
pub use error::{ErrorEnvelope, ErrorPayload, WireError};
