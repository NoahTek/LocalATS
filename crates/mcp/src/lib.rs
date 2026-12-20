#![deny(clippy::print_stdout)]

pub mod dto;
pub mod error;
pub mod prompts;
pub mod resources;
pub mod server;
pub mod state;
pub mod tools;
pub mod transport;

pub use error::McpAppError;
pub use server::LocalAtsMcpServer;
pub use state::McpState;
pub use transport::{build_http_router, serve_http, serve_stdio};
