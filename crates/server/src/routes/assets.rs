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

pub(crate) async fn health(State(state): State<ServerState>) -> Response {
    let db_check = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        run_blocking(&state.db, |db| {
            db.get_setting("__healthcheck__")
                .map(|_| ())
                .map_err(|e| ApiError::internal(format!("Health check DB error: {e}")))
        }),
    )
    .await;

    let (status, body) = match db_check {
        Ok(Ok(())) => (StatusCode::OK, serde_json::json!({ "status": "ok" })),
        _ => (
            StatusCode::SERVICE_UNAVAILABLE,
            serde_json::json!({ "status": "error", "error": "Database unavailable" }),
        ),
    };
    let mut res = (status, Json(body)).into_response();
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    res
}

pub(crate) async fn get_overview_data(
    State(state): State<ServerState>,
) -> Result<Json<OverviewData>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        ats::get_overview_data(&db).map_err(ApiError::from)
    })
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

    // SPA fallback for client routes (only if the final path segment has no known static extension)
    if !has_static_extension(asset_path) {
        if let Some(index) = UiAssets::get("index.html") {
            return asset_response("index.html", index.data.into_owned());
        }
    }

    (StatusCode::NOT_FOUND, "Not found").into_response()
}

fn has_static_extension(path: &str) -> bool {
    let last_segment = path.rsplit('/').next().unwrap_or(path);
    let Some((stem, ext)) = last_segment.rsplit_once('.') else {
        return false;
    };
    if stem.is_empty() || ext.is_empty() {
        return false;
    }
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "js" | "mjs"
            | "cjs"
            | "css"
            | "html"
            | "htm"
            | "json"
            | "map"
            | "svg"
            | "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "ico"
            | "avif"
            | "woff"
            | "woff2"
            | "ttf"
            | "otf"
            | "eot"
            | "wasm"
            | "txt"
            | "xml"
            | "webmanifest"
            | "pdf"
    )
}

// Keep CSP minimal while supporting the built Vite/Svelte SPA:
// - `object-src 'self'` allows inline PDF preview via `<object>`/`<embed>` from same-origin `/api/*/file` endpoints.
// - `script-src 'self'` has no `'unsafe-inline'` (theme bootstrap lives in `/theme-init.js`).
// - `'unsafe-inline'` on `style-src` is required for Svelte/Vite dynamic inline styles.
const SPA_CONTENT_SECURITY_POLICY: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; object-src 'self'; frame-ancestors 'none'; base-uri 'self'; form-action 'self'";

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
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(SPA_CONTENT_SECURITY_POLICY),
    );

    (headers, bytes).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use http_body_util::BodyExt;
    use localats_core::db::Database;

    #[tokio::test]
    async fn health_returns_ok_with_security_headers() {
        let state = ServerState {
            db: Database::open_in_memory().expect("in-memory db"),
            auth_token: None,
            loopback_only: false,
        };
        let res = health(State(state)).await;
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers()
                .get(header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok()),
            Some("no-store")
        );
        assert_eq!(
            res.headers()
                .get(header::X_CONTENT_TYPE_OPTIONS)
                .and_then(|v| v.to_str().ok()),
            Some("nosniff")
        );
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(json["status"], "ok");
    }
}
