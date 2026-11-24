//! Web URL & HTTP request action executor (`web` category) with strict scheme
//! validation and SSRF protection (`SEC-026`).

use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use crate::actions::executor::{
    ActionExecutorBackend, CommandOutput, DEFAULT_ACTION_TIMEOUT, MAX_ACTION_OUTPUT_BYTES,
};
use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct WebActionConfig {
    pub mode: String, // "open_url" | "http_request"
    pub url: String,
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub allow_local: Option<bool>,
}

impl WebActionConfig {
    pub fn validate(&self) -> AppResult<()> {
        match self.mode.as_str() {
            "open_url" => {}
            "http_request" => {
                let m = self
                    .method
                    .as_deref()
                    .unwrap_or("GET")
                    .trim()
                    .to_ascii_uppercase();
                if !matches!(m.as_str(), "GET" | "POST" | "PUT" | "DELETE" | "HEAD") {
                    return Err(AppError::Validation(format!(
                        "unsupported HTTP method '{m}'"
                    )));
                }
            }
            other => {
                return Err(AppError::Validation(format!(
                    "unsupported web action mode '{other}'"
                )));
            }
        }

        validate_web_url(&self.url, self.allow_local.unwrap_or(false))
    }

    pub fn execute(&self, backend: &dyn ActionExecutorBackend) -> AppResult<CommandOutput> {
        self.validate()?;
        let url = self.url.trim().to_string();
        match self.mode.as_str() {
            "open_url" => backend.run_command(
                "xdg-open",
                &[url],
                DEFAULT_ACTION_TIMEOUT,
                MAX_ACTION_OUTPUT_BYTES,
            ),
            "http_request" => {
                let method = self
                    .method
                    .as_deref()
                    .unwrap_or("GET")
                    .trim()
                    .to_ascii_uppercase();
                backend.http_request(
                    &method,
                    &url,
                    DEFAULT_ACTION_TIMEOUT,
                    MAX_ACTION_OUTPUT_BYTES,
                )
            }
            _ => unreachable!("validated above"),
        }
    }
}

pub fn validate_web_url(raw: &str, allow_local: bool) -> AppResult<()> {
    let url = raw.trim();
    if url.is_empty() || url.len() > 2048 || url.chars().any(|c| c.is_control()) {
        return Err(AppError::Validation(
            "web URL must be 1..=2048 printable characters".to_string(),
        ));
    }

    let lc = url.to_ascii_lowercase();
    let rest = if let Some(r) = lc.strip_prefix("http://") {
        r
    } else if let Some(r) = lc.strip_prefix("https://") {
        r
    } else {
        return Err(AppError::Security(
            "only http:// and https:// URLs are permitted".to_string(),
        ));
    };

    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return Err(AppError::Security(
            "URL authority is missing or contains forbidden credentials".to_string(),
        ));
    }

    let host = if authority.starts_with('[') {
        authority
            .trim_start_matches('[')
            .split(']')
            .next()
            .unwrap_or("")
    } else {
        authority.split(':').next().unwrap_or("")
    };

    if host.is_empty() {
        return Err(AppError::Validation("URL host is empty".to_string()));
    }

    if !allow_local && is_ssrf_local_or_metadata_host(host) {
        return Err(AppError::Security(format!(
            "SSRF protection blocked local/private/metadata host '{host}'"
        )));
    }

    Ok(())
}

fn is_ssrf_local_or_metadata_host(host: &str) -> bool {
    if host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host == "metadata.google.internal"
    {
        return true;
    }

    if let Ok(ip) = host.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => {
                v4.is_loopback()
                    || v4.is_private()
                    || v4.is_link_local()
                    || v4.is_unspecified()
                    || v4.is_broadcast()
                    || v4.is_multicast()
            }
            IpAddr::V6(v6) => {
                v6.is_loopback()
                    || v6.is_unspecified()
                    || v6.is_multicast()
                    || (v6.segments()[0] & 0xfe00) == 0xfc00
                    || (v6.segments()[0] & 0xffc0) == 0xfe80
            }
        };
    }

    false
}
