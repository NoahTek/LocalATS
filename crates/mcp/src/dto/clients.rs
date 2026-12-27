use localats_core::models::{Client, NewClient};
use localats_core::services::ats::PatchClient;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::common::{
    define_delete_response, deserialize_double_option, deserialize_non_null_patch_option,
    paginate_vec, ClientStatusDto, ClientStatusFilterDto,
};
use super::jobs::JobDto;
use super::notes::ClientNoteDto;
use super::pipeline::PipelineStageTemplateViewDto;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ClientDto {
    pub id: String,
    pub name: String,
    pub website: Option<String>,
    pub contact_name: Option<String>,
    pub contact_email: Option<String>,
    pub contact_phone: Option<String>,
    pub fee_percentage: Option<f64>,
    pub notes: Option<String>,
    pub default_pipeline_stages: Option<Vec<PipelineStageTemplateViewDto>>,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
}

impl From<Client> for ClientDto {
    fn from(v: Client) -> Self {
        Self {
            id: v.id,
            name: v.name,
            website: v.website,
            contact_name: v.contact_name,
            contact_email: v.contact_email,
            contact_phone: v.contact_phone,
            fee_percentage: v.fee_percentage,
            notes: v.notes,
            default_pipeline_stages: v
                .default_pipeline_stages
                .map(|stages| stages.into_iter().map(Into::into).collect()),
            status: v.status,
            created_at: v.created_at.to_rfc3339(),
            updated_at: v.updated_at.to_rfc3339(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListClientsRequest {
    #[schemars(description = "Filter by client status: 'active' (default), 'archived', or 'all'.")]
    pub status: Option<ClientStatusFilterDto>,
    #[schemars(description = "Maximum clients to return (default 100, range 1..=500).")]
    pub limit: Option<usize>,
    #[schemars(description = "Zero-based pagination offset (default 0).")]
    pub offset: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ListClientsResponse {
    pub clients: Vec<ClientDto>,
    pub total_returned: usize,
    pub has_more: bool,
}

impl ListClientsResponse {
    pub fn from_page(clients: Vec<Client>, limit: usize, offset: usize) -> Self {
        let (page, has_more) = paginate_vec(clients, limit, offset);
        let projected: Vec<ClientDto> = page.into_iter().map(Into::into).collect();
        let total_returned = projected.len();
        Self {
            clients: projected,
            total_returned,
            has_more,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetClientRequest {
    pub client_id: String,
    #[schemars(description = "Include client notes (default true).")]
    pub include_notes: Option<bool>,
    #[schemars(description = "Include non-archived jobs for this client (default true).")]
    pub include_jobs: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GetClientResponse {
    pub client: ClientDto,
    pub notes: Option<Vec<ClientNoteDto>>,
    pub jobs: Option<Vec<JobDto>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateClientRequest {
    #[schemars(description = "Client company name (required, non-empty).")]
    pub name: String,
    pub website: Option<String>,
    pub contact_name: Option<String>,
    pub contact_email: Option<String>,
    pub contact_phone: Option<String>,
    pub fee_percentage: Option<f64>,
    pub notes: Option<String>,
}

impl From<CreateClientRequest> for NewClient {
    fn from(r: CreateClientRequest) -> Self {
        Self {
            name: r.name,
            website: r.website,
            contact_name: r.contact_name,
            contact_email: r.contact_email,
            contact_phone: r.contact_phone,
            fee_percentage: r.fee_percentage,
            notes: r.notes,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateClientRequest {
    pub client_id: String,
    #[serde(default, deserialize_with = "deserialize_non_null_patch_option")]
    #[schemars(description = "Client name (omit to keep; null not allowed).")]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub website: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub contact_name: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub contact_email: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub contact_phone: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub fee_percentage: Option<Option<f64>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub notes: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_non_null_patch_option")]
    #[schemars(description = "Client status: 'active' or 'archived' (omit to keep).")]
    pub status: Option<ClientStatusDto>,
}

impl From<UpdateClientRequest> for PatchClient {
    fn from(r: UpdateClientRequest) -> Self {
        Self {
            name: r.name,
            website: r.website,
            contact_name: r.contact_name,
            contact_email: r.contact_email,
            contact_phone: r.contact_phone,
            fee_percentage: r.fee_percentage,
            notes: r.notes,
            status: r.status.map(|s| s.as_str().to_string()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteClientRequest {
    pub client_id: String,
    #[schemars(
        description = "Must be true to confirm cascading deletion of all jobs, stages, applications, notes, and events for this client."
    )]
    pub confirm: Option<bool>,
}

define_delete_response!(DeleteClientResponse, deleted_client_id);
