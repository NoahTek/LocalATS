use rmcp::model::{
    CallToolRequestParams, CallToolResponse, GetPromptRequestParams, GetPromptResponse,
    Implementation, ListPromptsResult, ListResourceTemplatesResult, ListResourcesResult,
    ListToolsResult, PaginatedRequestParams, ReadResourceRequestParams, ReadResourceResponse,
    ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData as McpProtocolError, RoleServer, ServerHandler};

use crate::prompts;
use crate::resources;
use crate::state::McpState;
use crate::tools;

/// MCP ServerHandler implementation for LocalATS.
#[derive(Clone)]
pub struct LocalAtsMcpServer {
    state: McpState,
}

impl LocalAtsMcpServer {
    pub fn new(state: McpState) -> Self {
        Self { state }
    }

    pub fn state(&self) -> &McpState {
        &self.state
    }
}

impl ServerHandler for LocalAtsMcpServer {
    fn get_info(&self) -> ServerConfig {
        let capabilities = ServerCapabilities::builder()
            .enable_tools()
            .enable_resources()
            .enable_prompts()
            .build();

        let instructions = if self.state.read_only {
            "LocalATS MCP server running in READ-ONLY mode (--read-only). Only read-only query tools, resources, and prompts are available."
        } else {
            "LocalATS MCP server providing local-first ATS tools, resources, and recruiting workflow prompts backed by SQLite."
        };

        ServerConfig::new(capabilities)
            .with_server_info(Implementation::new(
                env!("CARGO_PKG_NAME"),
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(instructions)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpProtocolError> {
        Ok(ListToolsResult::with_all_items(tools::list_tools_for_state(
            &self.state,
        )))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        tools::get_tool_for_state(&self.state, name)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpProtocolError> {
        tools::call_tool(&self.state, request)
            .await
            .map(CallToolResponse::Complete)
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, McpProtocolError> {
        Ok(ListResourcesResult::with_all_items(
            resources::list_resources(),
        ))
    }

    async fn list_resource_templates(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourceTemplatesResult, McpProtocolError> {
        Ok(ListResourceTemplatesResult::with_all_items(
            resources::list_resource_templates(),
        ))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, McpProtocolError> {
        resources::read_resource(&self.state, &request.uri)
            .await
            .map(ReadResourceResponse::Complete)
    }

    async fn list_prompts(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, McpProtocolError> {
        Ok(ListPromptsResult::with_all_items(prompts::list_prompts()))
    }

    async fn get_prompt(
        &self,
        request: GetPromptRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<GetPromptResponse, McpProtocolError> {
        prompts::get_prompt(&self.state, &request.name, request.arguments)
            .await
            .map(GetPromptResponse::Complete)
    }
}
