use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::Json;
use localats_core::models::{Client, ClientNote, NewClient, UpdateClient};
use localats_core::services::ats;
use serde::Deserialize;

use crate::common::{
    map_db_err, paginate_vec, resolve_pagination, run_blocking, ApiError, ClientJobNoteBody,
    ServerState, DEFAULT_LIST_LIMIT, MAX_LIST_LIMIT,
};

#[derive(Deserialize)]
pub(crate) struct ListClientsQuery {
    limit: Option<usize>,
    offset: Option<usize>,
}

pub(crate) async fn list_clients(
    State(state): State<ServerState>,
    Query(query): Query<ListClientsQuery>,
) -> Result<Json<Vec<Client>>, ApiError> {
    let (limit, offset) = resolve_pagination(
        query.limit,
        query.offset,
        DEFAULT_LIST_LIMIT,
        MAX_LIST_LIMIT,
    );
    let res = run_blocking(&state.db, move |db| db.list_clients().map_err(map_db_err)).await?;
    Ok(Json(paginate_vec(res, offset, limit)))
}

pub(crate) async fn list_archived_clients(
    State(state): State<ServerState>,
    Query(query): Query<ListClientsQuery>,
) -> Result<Json<Vec<Client>>, ApiError> {
    let (limit, offset) = resolve_pagination(
        query.limit,
        query.offset,
        DEFAULT_LIST_LIMIT,
        MAX_LIST_LIMIT,
    );
    let res = run_blocking(&state.db, move |db| {
        db.list_archived_clients().map_err(map_db_err)
    })
    .await?;
    Ok(Json(paginate_vec(res, offset, limit)))
}

pub(crate) async fn create_client(
    State(state): State<ServerState>,
    Json(client): Json<NewClient>,
) -> Result<Json<Client>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        db.create_client(&client).map_err(map_db_err)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn update_client(
    State(state): State<ServerState>,
    AxumPath(client_id): AxumPath<String>,
    Json(client): Json<UpdateClient>,
) -> Result<Json<Client>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        ats::update_client(&db, &client_id, client).map_err(ApiError::from)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn delete_client(
    State(state): State<ServerState>,
    AxumPath(client_id): AxumPath<String>,
) -> Result<StatusCode, ApiError> {
    run_blocking(&state.db, move |db| {
        ats::delete_client(&db, &client_id).map_err(ApiError::from)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn list_client_notes(
    State(state): State<ServerState>,
    AxumPath(client_id): AxumPath<String>,
) -> Result<Json<Vec<ClientNote>>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        db.list_client_notes(&client_id).map_err(map_db_err)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn add_client_note(
    State(state): State<ServerState>,
    AxumPath(client_id): AxumPath<String>,
    Json(body): Json<ClientJobNoteBody>,
) -> Result<Json<ClientNote>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        ats::add_client_note(&db, &client_id, &body.content, body.pinned.unwrap_or(false))
            .map_err(ApiError::from)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn update_client_note(
    State(state): State<ServerState>,
    AxumPath(note_id): AxumPath<String>,
    Json(body): Json<ClientJobNoteBody>,
) -> Result<Json<ClientNote>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        ats::patch_client_note(&db, &note_id, Some(&body.content), body.pinned)
            .map_err(ApiError::from)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn delete_client_note(
    State(state): State<ServerState>,
    AxumPath(note_id): AxumPath<String>,
) -> Result<StatusCode, ApiError> {
    run_blocking(&state.db, move |db| {
        db.delete_client_note(&note_id).map_err(map_db_err)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use localats_core::db::Database;

    #[tokio::test]
    async fn test_list_clients_pagination_and_clamping() {
        let db = Database::open_in_memory().expect("in-memory db");
        for i in 0..5 {
            db.create_client(&NewClient {
                name: format!("Client {i:02}"),
                website: None,
                contact_name: None,
                contact_email: None,
                contact_phone: None,
                fee_percentage: None,
                notes: None,
            })
            .expect("create client");
        }
        let state = ServerState {
            db,
            auth_token: None,
            loopback_only: true,
        };

        let Json(all) = list_clients(
            State(state.clone()),
            Query(ListClientsQuery {
                limit: None,
                offset: None,
            }),
        )
        .await
        .expect("default list");
        assert_eq!(all.len(), 5);

        let Json(page) = list_clients(
            State(state.clone()),
            Query(ListClientsQuery {
                limit: Some(2),
                offset: Some(1),
            }),
        )
        .await
        .expect("paged list");
        assert_eq!(page.len(), 2);
        assert_eq!(page[0].name, "Client 01");
        assert_eq!(page[1].name, "Client 02");

        let Json(clamped_zero) = list_clients(
            State(state.clone()),
            Query(ListClientsQuery {
                limit: Some(0),
                offset: None,
            }),
        )
        .await
        .expect("zero limit clamped to 1");
        assert_eq!(clamped_zero.len(), 1);

        let Json(past_end) = list_clients(
            State(state),
            Query(ListClientsQuery {
                limit: Some(10),
                offset: Some(10),
            }),
        )
        .await
        .expect("offset past end");
        assert!(past_end.is_empty());
    }
}
