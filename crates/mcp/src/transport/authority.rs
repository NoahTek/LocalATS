use axum::http::uri::{Authority, Uri};
use axum::http::{header, HeaderMap, StatusCode};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct NormalizedAuthority {
    pub(super) host: String,
    pub(super) port: Option<u16>,
}

impl NormalizedAuthority {
    pub(super) fn format_authority(&self) -> String {
        if self.host.contains(':') {
            match self.port {
                Some(port) => format!("[{}]:{port}", self.host),
                None => format!("[{}]", self.host),
            }
        } else {
            match self.port {
                Some(port) => format!("{}:{port}", self.host),
                None => self.host.clone(),
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ParsedOrigin {
    authority: NormalizedAuthority,
    default_port: u16,
}

impl ParsedOrigin {
    fn effective_port(&self) -> u16 {
        self.authority.port.unwrap_or(self.default_port)
    }

    pub(super) fn matches_request_host(&self, host: &NormalizedAuthority) -> bool {
        if self.authority.host != host.host {
            return false;
        }
        match host.port {
            Some(host_port) => self.effective_port() == host_port,
            None => self.effective_port() == self.default_port,
        }
    }

    pub(super) fn matches_allowed_entry(&self, allowed: &NormalizedAuthority) -> bool {
        if self.authority.host != allowed.host {
            return false;
        }
        match allowed.port {
            Some(allowed_port) => self.effective_port() == allowed_port,
            None => true,
        }
    }
}

pub(super) fn parse_allowed_hosts(
    allowed_hosts: &[String],
) -> anyhow::Result<Vec<NormalizedAuthority>> {
    let mut parsed = Vec::new();
    for raw in allowed_hosts {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let authority = parse_clean_authority(trimmed).ok_or_else(|| {
            anyhow::anyhow!(
                "Invalid --allowed-hosts entry '{trimmed}': expected hostname, IPv4, [IPv6], or host:port"
            )
        })?;
        parsed.push(authority);
    }
    Ok(parsed)
}

pub(super) fn default_loopback_authorities() -> Vec<NormalizedAuthority> {
    vec![
        NormalizedAuthority {
            host: "localhost".to_string(),
            port: None,
        },
        NormalizedAuthority {
            host: "127.0.0.1".to_string(),
            port: None,
        },
        NormalizedAuthority {
            host: "::1".to_string(),
            port: None,
        },
    ]
}

pub(super) fn resolve_effective_allowed_hosts(
    loopback_only: bool,
    parsed_allowed_hosts: &[NormalizedAuthority],
) -> Vec<NormalizedAuthority> {
    if !parsed_allowed_hosts.is_empty() {
        parsed_allowed_hosts.to_vec()
    } else if loopback_only {
        default_loopback_authorities()
    } else {
        Vec::new()
    }
}

pub(super) fn parse_clean_authority(raw: &str) -> Option<NormalizedAuthority> {
    if raw.is_empty()
        || raw.chars().any(|c| c.is_whitespace() || c.is_control())
        || raw.contains('@')
        || raw.contains('/')
        || raw.contains('?')
        || raw.contains('#')
        || raw.contains('\\')
    {
        return None;
    }

    let authority = Authority::try_from(raw).ok()?;
    if authority.as_str().contains('@') {
        return None;
    }

    let raw_host = authority.host();
    let host = if let Some(rest) = raw_host.strip_prefix('[') {
        rest.strip_suffix(']')?.to_ascii_lowercase()
    } else {
        if raw_host.contains('[') || raw_host.contains(']') {
            return None;
        }
        raw_host.to_ascii_lowercase()
    };

    if host.is_empty() {
        return None;
    }

    let port = match raw.strip_prefix('[') {
        Some(rest) => {
            let after_bracket = rest.split_once(']')?.1;
            if after_bracket.is_empty() {
                None
            } else {
                let port_str = after_bracket.strip_prefix(':')?;
                if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                Some(port_str.parse::<u16>().ok()?)
            }
        }
        None => match raw.split_once(':') {
            None => None,
            Some((_, port_str)) => {
                if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                Some(port_str.parse::<u16>().ok()?)
            }
        },
    };

    Some(NormalizedAuthority { host, port })
}

pub(super) fn host_matches_allowed_auth(
    host: &NormalizedAuthority,
    allowed_hosts: &[NormalizedAuthority],
) -> bool {
    allowed_hosts.iter().any(|allowed| {
        allowed.host == host.host
            && match allowed.port {
                Some(port) => host.port == Some(port),
                None => true,
            }
    })
}

pub(super) fn extract_origin_authority(origin: &str) -> Option<ParsedOrigin> {
    if origin.is_empty()
        || origin.chars().any(|c| c.is_whitespace() || c.is_control())
        || origin.eq_ignore_ascii_case("null")
        || origin.contains('@')
        || origin.contains('#')
        || origin.contains('\\')
    {
        return None;
    }

    let uri = Uri::try_from(origin).ok()?;
    let scheme = uri.scheme_str()?;
    let default_port = if scheme.eq_ignore_ascii_case("http") {
        80
    } else if scheme.eq_ignore_ascii_case("https") {
        443
    } else {
        return None;
    };
    if uri.query().is_some() {
        return None;
    }
    let path = uri.path();
    if !path.is_empty() && path != "/" {
        return None;
    }

    let authority = uri.authority()?;
    if authority.as_str().contains('@') {
        return None;
    }
    let parsed_authority = parse_clean_authority(authority.as_str())?;
    Some(ParsedOrigin {
        authority: parsed_authority,
        default_port,
    })
}

pub(super) fn extract_singleton_header(
    headers: &HeaderMap,
    name: header::HeaderName,
) -> Result<Option<&str>, StatusCode> {
    let mut values = headers.get_all(name).iter();
    let Some(first) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() {
        return Err(StatusCode::FORBIDDEN);
    }
    let value = first.to_str().map_err(|_| StatusCode::FORBIDDEN)?;
    Ok(Some(value))
}
