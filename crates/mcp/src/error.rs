use std::fmt;

use localats_core::services::ats::AtsError;
use rmcp::model::{CallToolResult, ContentBlock, ErrorData as McpProtocolError};

/// Application-level error for MCP tool handlers and blocking DB operations.
#[derive(Debug)]
pub enum McpAppError {
    NotFound(String),
    Validation(String),
    ReadOnly(String),
    Internal(String),
}

const SANITIZED_INTERNAL_ERROR: &str = "Internal server error";

impl McpAppError {
    pub fn not_found(msg: impl Into<String>) -> Self {
        Self::NotFound(msg.into())
    }

    pub fn validation(msg: impl Into<String>) -> Self {
        Self::Validation(msg.into())
    }

    pub fn read_only(msg: impl Into<String>) -> Self {
        Self::ReadOnly(msg.into())
    }

    pub fn internal(msg: impl Into<String>) -> Self {
        Self::Internal(msg.into())
    }

    /// Convert into an MCP tool result with `is_error = true` for domain/validation errors,
    /// or a protocol error for unexpected internal failures.
    pub fn into_tool_result(self) -> Result<CallToolResult, McpProtocolError> {
        match self {
            Self::NotFound(msg) | Self::Validation(msg) | Self::ReadOnly(msg) => {
                Ok(CallToolResult::error(vec![ContentBlock::text(msg)]))
            }
            Self::Internal(msg) => {
                tracing::error!(error = %msg, "MCP internal error");
                Err(McpProtocolError::internal_error(
                    SANITIZED_INTERNAL_ERROR,
                    None,
                ))
            }
        }
    }
}

impl fmt::Display for McpAppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(msg)
            | Self::Validation(msg)
            | Self::ReadOnly(msg)
            | Self::Internal(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for McpAppError {}

impl From<AtsError> for McpAppError {
    fn from(err: AtsError) -> Self {
        match err {
            AtsError::NotFound(msg) => Self::NotFound(msg),
            AtsError::Validation(msg) => Self::Validation(msg),
            AtsError::Internal(msg) => Self::Internal(msg),
        }
    }
}

impl From<anyhow::Error> for McpAppError {
    fn from(err: anyhow::Error) -> Self {
        Self::Internal(format!("{err:#}"))
    }
}

impl From<McpAppError> for McpProtocolError {
    fn from(err: McpAppError) -> Self {
        match err {
            McpAppError::NotFound(msg) => McpProtocolError::resource_not_found(msg, None),
            McpAppError::Validation(msg) | McpAppError::ReadOnly(msg) => {
                McpProtocolError::invalid_params(msg, None)
            }
            McpAppError::Internal(msg) => {
                tracing::error!(error = %msg, "MCP internal error");
                McpProtocolError::internal_error(SANITIZED_INTERNAL_ERROR, None)
            }
        }
    }
}
