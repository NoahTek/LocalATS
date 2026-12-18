use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use localats_core::services::ats::{self, OverviewData};
use rust_embed::RustEmbed;

use crate::common::{run_blocking, ApiError, ServerState};

#[derive(RustEmbed)]
#[folder = "../../ui/dist"]
struct UiAssets;

pub(crate) async fn health() -> impl IntoResponse {
    Json(serde_json::json!({ "status": "ok" }))
}

pub(crate) async fn get_overview_data(
    State(state): State<ServerState>,
) -> Result<Json<OverviewData>, ApiError> {
    let res =
        run_blocking(&state.db, move |db| ats::get_overview_data(&db).map_err(ApiError::internal))
            .await?;
    Ok(Json(res))
}

pub(crate) async fn serve_spa(uri: axum::http::Uri) -> impl IntoResponse {
    let req_path = uri.path().trim_start_matches('/');
    let asset_path = if req_path.is_empty() {
        "index.html"
    } else {
        req_path
    };

    if let Some(file) = UiAssets::get(asset_path) {
        return asset_response(asset_path, file.data.into_owned());
    }

    // SPA fallback for client routes (only if no file extension was requested)
    if !asset_path.contains('.') {
        if let Some(index) = UiAssets::get("index.html") {
            return asset_response("index.html", index.data.into_owned());
        }
    }

    (StatusCode::NOT_FOUND, "Not found").into_response()
}

fn asset_response(path: &str, bytes: Vec<u8>) -> Response {
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let cache = if path.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };

    let mut headers = HeaderMap::new();
    if let Ok(val) = HeaderValue::from_str(mime.as_ref()) {
        headers.insert(header::CONTENT_TYPE, val);
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );

    (headers, bytes).into_response()
}
