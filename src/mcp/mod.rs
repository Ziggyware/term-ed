//! Model Context Protocol (MCP) support for termed.
//!
//! Client side: connects to autodiscovered servers over stdio or
//! streamable HTTP (`client`, `http`), with AuthorityLattice enforcement
//! on every call (`authority`) and a gated sampling/roots/elicitation
//! host (`host`). Server side: term-ed exposes its own tools to other
//! agents over stdio or token-authenticated loopback HTTP, with
//! one-click registration into Claude/Cursor/VS Code/Zed configs
//! (`server`).

pub mod authority;
pub mod client;
pub mod host;
pub mod http;
pub mod server;
pub mod tools;
pub mod types;

pub use authority::AuthorityGate;
pub use client::{McpClient, McpHost, McpHub, McpNotification, McpServerConfig, NullHost};
pub use host::ProviderHost;
pub use tools::standard_mcp_tools;
pub use types::{McpContent, McpTool, McpToolResult};
