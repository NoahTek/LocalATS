use localats_core::models::NewClient;
use localats_core::services::ats::{self, PatchClient};

use crate::dto::{
    ClientDto, CreateClientRequest, DEFAULT_LIST_LIMIT, DeleteClientRequest, DeleteClientResponse,
    GetClientRequest, GetClientResponse, ListClientsRequest, ListClientsResponse, MAX_LIST_LIMIT,
    UpdateClientRequest, paginate_vec, require_delete_confirmation, validate_limit,
};
use crate::error::McpAppError;
use crate::state::McpState;

pub async fn list_clients(
    state: &McpState,
    req: ListClientsRequest,
) -> Result<ListClientsResponse, McpAppError> {
    let limit = validate_limit(req.limit, DEFAULT_LIST_LIMIT, MAX_LIST_LIMIT)?;
    let offset = req.offset.unwrap_or(0);
    let status_filter = req.status.unwrap_or_default().as_str().to_string();

    state
        .run_blocking(move |db| {
            let clients = ats::list_clients(&db, Some(&status_filter))?;
            let (page, has_more) = paginate_vec(clients, limit, offset);
            let total_returned = page.len();
            Ok(ListClientsResponse {
                clients: page.into_iter().map(Into::into).collect(),
                total_returned,
                has_more,
            })
        })
        .await
}

pub async fn get_client(
    state: &McpState,
    req: GetClientRequest,
) -> Result<GetClientResponse, McpAppError> {
    let client_id = req.client_id;
    let include_notes = req.include_notes.unwrap_or(true);
    let include_jobs = req.include_jobs.unwrap_or(true);

    state
        .run_blocking(move |db| {
            let client = ats::get_client(&db, client_id)?;
            let notes = if include_notes {
                Some(
                    ats::list_client_notes(&db, client_id)?
                        .into_iter()
                        .map(Into::into)
                        .collect(),
                )
            } else {
                None
            };
            let jobs = if include_jobs {
                Some(
                    ats::list_jobs(&db, Some(client_id), Some("active"))?
                        .into_iter()
                        .map(Into::into)
                        .collect(),
                )
            } else {
                None
            };
            Ok(GetClientResponse {
                client: client.into(),
                notes,
                jobs,
            })
        })
        .await
}

pub async fn create_client(
    state: &McpState,
    req: CreateClientRequest,
) -> Result<ClientDto, McpAppError> {
    state.ensure_writable()?;
    let new_client: NewClient = req.into();

    state
        .run_blocking(move |db| Ok(ats::create_client(&db, new_client)?.into()))
        .await
}

pub async fn update_client(
    state: &McpState,
    req: UpdateClientRequest,
) -> Result<ClientDto, McpAppError> {
    state.ensure_writable()?;
    let client_id = req.client_id;
    let patch: PatchClient = req.into();

    state
        .run_blocking(move |db| Ok(ats::patch_client(&db, client_id, patch)?.into()))
        .await
}

pub async fn delete_client(
    state: &McpState,
    req: DeleteClientRequest,
) -> Result<DeleteClientResponse, McpAppError> {
    state.ensure_writable()?;
    require_delete_confirmation(
        req.confirm,
        &format!("client {}", req.client_id),
        "all jobs, pipeline stages, applications, notes, and calendar events for this client",
    )?;
    let client_id = req.client_id;

    state
        .run_blocking(move |db| {
            ats::delete_client(&db, client_id).map_err(|e| ats::map_ats_err_str(&e))?;
            Ok(DeleteClientResponse {
                deleted_client_id: client_id,
                status: "deleted".to_string(),
            })
        })
        .await
}
