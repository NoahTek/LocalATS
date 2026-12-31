use anyhow::{bail, Context, Result};

use super::{MAX_SYNC_INTERVAL_SECS, MIN_SYNC_INTERVAL_SECS};

/// Clamp `sync_interval_secs` to the supported upper bound.
pub fn clamp_sync_interval_secs(secs: u64) -> u64 {
    secs.min(MAX_SYNC_INTERVAL_SECS)
}

fn allow_insecure_http() -> bool {
    matches!(
        std::env::var("LOCALATS_ALLOW_INSECURE_HTTP")
            .ok()
            .as_deref()
            .map(str::trim),
        Some("1") | Some("true") | Some("TRUE") | Some("yes") | Some("YES")
    )
}

fn is_loopback_url(url: &reqwest::Url) -> bool {
    match url.host_str() {
        Some(host) => {
            if host.eq_ignore_ascii_case("localhost") {
                return true;
            }
            let stripped = host.trim_start_matches('[').trim_end_matches(']');
            stripped
                .parse::<std::net::IpAddr>()
                .map(|ip| ip.is_loopback())
                .unwrap_or(false)
        }
        None => false,
    }
}

pub(super) fn validate_base_url_with_policy(
    base_url: &str,
    allow_insecure: bool,
) -> Result<String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        bail!("Sync server URL must not be empty");
    }

    let parsed = reqwest::Url::parse(trimmed)
        .with_context(|| format!("Invalid sync server URL '{trimmed}'"))?;
    let scheme = parsed.scheme();
    if scheme != "http" && scheme != "https" {
        bail!("Sync server URL must use http or https scheme (got '{scheme}')");
    }
    if parsed.host_str().is_none() {
        bail!("Sync server URL must include a host");
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        bail!("Sync server URL must not include embedded credentials");
    }
    if parsed.query().is_some() {
        bail!("Sync server URL must not include a query string");
    }
    if parsed.fragment().is_some() {
        bail!("Sync server URL must not include a fragment");
    }
    if scheme == "http" && !is_loopback_url(&parsed) && !allow_insecure {
        bail!(
            "Refusing non-loopback plain HTTP sync server URL '{trimmed}'. Use https:// (or set LOCALATS_ALLOW_INSECURE_HTTP=1 to override)."
        );
    }

    Ok(trimmed.to_string())
}

/// Validate and normalize a sync server base URL (stripping trailing slashes).
///
/// Enforces:
/// - Non-empty `http` or `https` URL with a host.
/// - No embedded userinfo (`user:pass@`), query string (`?...`), or fragment (`#...`).
/// - HTTPS for non-loopback hosts unless `LOCALATS_ALLOW_INSECURE_HTTP` is set.
pub(crate) fn validate_base_url(base_url: &str) -> Result<String> {
    validate_base_url_with_policy(base_url, allow_insecure_http())
}

/// Validate user-supplied sync configuration inputs before persisting them.
///
/// - When `server_url` is non-empty, validates it via [`validate_base_url`].
/// - Requires `sync_interval_secs` within `MIN_SYNC_INTERVAL_SECS..=MAX_SYNC_INTERVAL_SECS`.
pub fn validate_sync_config_inputs(server_url: &str, sync_interval_secs: u64) -> Result<()> {
    let trimmed_url = server_url.trim();
    if !trimmed_url.is_empty() {
        validate_base_url(trimmed_url)?;
    }

    if !(MIN_SYNC_INTERVAL_SECS..=MAX_SYNC_INTERVAL_SECS).contains(&sync_interval_secs) {
        bail!(
            "Sync interval must be between {MIN_SYNC_INTERVAL_SECS} and {MAX_SYNC_INTERVAL_SECS} seconds (got {sync_interval_secs})"
        );
    }

    Ok(())
}
