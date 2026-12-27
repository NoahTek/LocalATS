use localats_core::models::NewClient;
use localats_core::services::ats::{self, PatchClient};

use crate::dto::{
    paginate_vec, require_delete_confirmation, validate_limit, ClientDto, CreateClientRequest,
    DeleteClientRequest, DeleteClientResponse, GetClientRequest, GetClientResponse,
    ListClientsRequest, ListClientsResponse, UpdateClientRequest, DEFAULT_LIST_LIMIT,
    MAX_LIST_LIMIT,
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
            let client = ats::get_client(&db, &client_id)?;
            let notes = if include_notes {
                Some(
                    ats::list_client_notes(&db, &client_id)?
                        .into_iter()
                        .map(Into::into)
                        .collect(),
                )
            } else {
                None
            };
            let jobs = if include_jobs {
                Some(
                    ats::list_jobs(&db, Some(&client_id), Some("active"))?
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
    super::check_max_bytes(&req.name, super::MAX_SHORT_TEXT_BYTES, "name")?;
    super::check_opt_max_bytes(
        req.website.as_deref(),
        super::MAX_SHORT_TEXT_BYTES,
        "website",
    )?;
    super::check_opt_max_bytes(
        req.contact_name.as_deref(),
        super::MAX_SHORT_TEXT_BYTES,
        "contact_name",
    )?;
    super::check_opt_max_bytes(
        req.contact_email.as_deref(),
        super::MAX_SHORT_TEXT_BYTES,
        "contact_email",
    )?;
    super::check_opt_max_bytes(
        req.contact_phone.as_deref(),
        super::MAX_SHORT_TEXT_BYTES,
        "contact_phone",
    )?;
    super::check_opt_max_bytes(req.notes.as_deref(), super::MAX_MEDIUM_TEXT_BYTES, "notes")?;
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
    super::check_opt_max_bytes(req.name.as_deref(), super::MAX_SHORT_TEXT_BYTES, "name")?;
    super::check_opt_patch_max_bytes(req.website.as_ref(), super::MAX_SHORT_TEXT_BYTES, "website")?;
    super::check_opt_patch_max_bytes(
        req.contact_name.as_ref(),
        super::MAX_SHORT_TEXT_BYTES,
        "contact_name",
    )?;
    super::check_opt_patch_max_bytes(
        req.contact_email.as_ref(),
        super::MAX_SHORT_TEXT_BYTES,
        "contact_email",
    )?;
    super::check_opt_patch_max_bytes(
        req.contact_phone.as_ref(),
        super::MAX_SHORT_TEXT_BYTES,
        "contact_phone",
    )?;
    super::check_opt_patch_max_bytes(req.notes.as_ref(), super::MAX_MEDIUM_TEXT_BYTES, "notes")?;
    let client_id = req.client_id.clone();
    let patch: PatchClient = req.into();

    state
        .run_blocking(move |db| Ok(ats::patch_client(&db, &client_id, patch)?.into()))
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
            ats::delete_client(&db, &client_id)?;
            Ok(DeleteClientResponse {
                deleted_client_id: client_id,
                status: "deleted".to_string(),
            })
        })
        .await
}
