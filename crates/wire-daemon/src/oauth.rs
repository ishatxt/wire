//! MCP `2026-07-28` OAuth 2.1 Discovery, RFC 9728 Protected Resource Metadata,
//! RFC 8414 Authorization Server Metadata, PKCE S256, and Client ID Metadata Documents (CIMD).

use crate::state::AppState;
use axum::{
    body::Bytes,
    extract::{Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse, Redirect, Response},
    Json,
};
use rand::rngs::OsRng;
use rand::RngCore;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;

const SCOPES_SUPPORTED: &[&str] = &["mcp:read", "mcp:write", "mcp:exec"];
const CONSENT_TTL: Duration = Duration::from_secs(5 * 60);
const AUTH_CODE_TTL: Duration = Duration::from_secs(60);
const MAX_PENDING_CONSENTS: usize = 64;
const MAX_AUTH_CODES: usize = 128;
const CIMD_TIMEOUT: Duration = Duration::from_secs(3);
const CIMD_MAX_BYTES: usize = 16 * 1024;
const TOKEN_EXPIRES_IN_SECS: u64 = 30 * 24 * 60 * 60;
const BASE64URL_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

#[derive(Debug, Clone)]
struct PendingConsent {
    client_id: String,
    client_name: String,
    redirect_uri: String,
    scope: String,
    state: String,
    code_challenge: String,
    created_at: Instant,
}

#[derive(Debug, Clone)]
struct AuthCode {
    client_id: String,
    client_name: String,
    redirect_uri: String,
    scope: String,
    code_challenge: String,
    created_at: Instant,
}

/// Thread-safe ephemeral store for OAuth 2.1 consent nonces and single-use authorization codes.
pub struct OAuthStore {
    pending: RwLock<HashMap<String, PendingConsent>>,
    codes: RwLock<HashMap<String, AuthCode>>,
}

impl Default for OAuthStore {
    fn default() -> Self {
        Self::new()
    }
}

impl OAuthStore {
    pub fn new() -> Self {
        Self {
            pending: RwLock::new(HashMap::new()),
            codes: RwLock::new(HashMap::new()),
        }
    }

    fn insert_pending(&self, nonce: String, consent: PendingConsent) {
        let mut map = self.pending.write().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, v| v.created_at.elapsed() < CONSENT_TTL);
        if map.len() >= MAX_PENDING_CONSENTS {
            if let Some(oldest_key) = map
                .iter()
                .min_by_key(|(_, v)| v.created_at)
                .map(|(k, _)| k.clone())
            {
                map.remove(&oldest_key);
            }
        }
        map.insert(nonce, consent);
    }

    fn take_pending(&self, nonce: &str) -> Option<PendingConsent> {
        let mut map = self.pending.write().unwrap_or_else(|e| e.into_inner());
        let entry = map.remove(nonce)?;
        if entry.created_at.elapsed() < CONSENT_TTL {
            Some(entry)
        } else {
            None
        }
    }

    fn insert_code(&self, code: String, entry: AuthCode) {
        let mut map = self.codes.write().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, v| v.created_at.elapsed() < AUTH_CODE_TTL);
        if map.len() >= MAX_AUTH_CODES {
            if let Some(oldest_key) = map
                .iter()
                .min_by_key(|(_, v)| v.created_at)
                .map(|(k, _)| k.clone())
            {
                map.remove(&oldest_key);
            }
        }
        map.insert(code, entry);
    }

    fn take_code(&self, code: &str) -> Option<AuthCode> {
        let mut map = self.codes.write().unwrap_or_else(|e| e.into_inner());
        let entry = map.remove(code)?;
        if entry.created_at.elapsed() < AUTH_CODE_TTL {
            Some(entry)
        } else {
            None
        }
    }
}

/// Safely derive the public origin (`http(s)://host[:port]`) from proxy/request headers.
pub fn derive_public_origin(headers: &HeaderMap, fallback_port: u16) -> String {
    let proto = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .and_then(|raw| raw.split(',').next())
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| s == "http" || s == "https")
        .unwrap_or_else(|| "http".to_string());

    let raw_host = headers
        .get("x-forwarded-host")
        .or_else(|| headers.get(header::HOST))
        .and_then(|v| v.to_str().ok())
        .and_then(|raw| raw.split(',').next())
        .map(str::trim);

    let host = match raw_host {
        Some(h) if is_safe_host_header(h) => h.to_string(),
        _ => format!("127.0.0.1:{fallback_port}"),
    };

    format!("{proto}://{host}")
}

/// Build the RFC 9728 `WWW-Authenticate` challenge header pointing MCP clients to discovery.
pub fn www_authenticate_header(headers: &HeaderMap, mcp_port: u16) -> String {
    let origin = derive_public_origin(headers, mcp_port);
    format!(
        "Bearer realm=\"wire\", resource_metadata=\"{origin}/.well-known/oauth-protected-resource\""
    )
}

fn is_safe_host_header(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 255
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'[' | b']'))
}

/// RFC 9728 Protected Resource Metadata (`/.well-known/oauth-protected-resource`).
pub async fn protected_resource_metadata_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let mcp_port = state.config.read().await.mcp_port;
    let origin = derive_public_origin(&headers, mcp_port);
    (
        [(header::CACHE_CONTROL, "public, max-age=300")],
        Json(json!({
            "resource": format!("{origin}/mcp"),
            "authorization_servers": [origin],
            "bearer_methods_supported": ["header"],
            "scopes_supported": SCOPES_SUPPORTED,
            "resource_documentation": "https://github.com/ishatxt/wire",
        })),
    )
}

/// RFC 8414 Authorization Server Metadata (`/.well-known/oauth-authorization-server`).
pub async fn authorization_server_metadata_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let mcp_port = state.config.read().await.mcp_port;
    let origin = derive_public_origin(&headers, mcp_port);
    (
        [(header::CACHE_CONTROL, "public, max-age=300")],
        Json(json!({
            "issuer": origin,
            "authorization_endpoint": format!("{origin}/oauth/authorize"),
            "token_endpoint": format!("{origin}/oauth/token"),
            "response_types_supported": ["code"],
            "grant_types_supported": ["authorization_code"],
            "code_challenge_methods_supported": ["S256"],
            "token_endpoint_auth_methods_supported": ["none"],
            "scopes_supported": SCOPES_SUPPORTED,
            "client_id_metadata_document_supported": true,
            "service_documentation": "https://github.com/ishatxt/wire",
        })),
    )
}

#[derive(Debug, Deserialize)]
pub struct AuthorizeQuery {
    #[serde(default)]
    response_type: String,
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    redirect_uri: String,
    #[serde(default)]
    scope: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    code_challenge: String,
    #[serde(default)]
    code_challenge_method: String,
}

/// Render the Obsidian Glass OAuth 2.1 consent page (`GET /oauth/authorize`).
pub async fn authorize_get_handler(
    State(state): State<Arc<AppState>>,
    Query(q): Query<AuthorizeQuery>,
) -> Response {
    if q.response_type.trim() != "code" {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "unsupported_response_type", "error_description": "only response_type=code is supported" })),
        )
            .into_response();
    }

    let client_id = q.client_id.trim();
    if client_id.is_empty() || client_id.len() > 512 {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid_request", "error_description": "missing or invalid client_id" })),
        )
            .into_response();
    }

    let redirect_uri = q.redirect_uri.trim();
    if !is_allowed_redirect_uri(redirect_uri) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid_request", "error_description": "redirect_uri must use https:// or loopback http://" })),
        )
            .into_response();
    }

    let method = q.code_challenge_method.trim();
    let challenge = q.code_challenge.trim();
    if method != "S256" || challenge.len() < 43 || challenge.len() > 128 {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid_request", "error_description": "PKCE code_challenge with code_challenge_method=S256 is required" })),
        )
            .into_response();
    }

    let scope = normalize_scope(&q.scope);
    let client_name = resolve_client_display_name(client_id).await;
    let nonce = random_token(24);

    state.oauth.insert_pending(
        nonce.clone(),
        PendingConsent {
            client_id: client_id.to_string(),
            client_name: client_name.clone(),
            redirect_uri: redirect_uri.to_string(),
            scope: scope.clone(),
            state: q.state.trim().to_string(),
            code_challenge: challenge.to_string(),
            created_at: Instant::now(),
        },
    );

    let html = render_consent_html(&client_name, client_id, redirect_uri, &scope, &nonce);
    (
        StatusCode::OK,
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::X_FRAME_OPTIONS, "DENY"),
            (
                header::CONTENT_SECURITY_POLICY,
                "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'",
            ),
        ],
        Html(html),
    )
        .into_response()
}

/// Process the user's Approve / Deny decision on the consent screen (`POST /oauth/authorize/decision`).
pub async fn authorize_post_handler(State(state): State<Arc<AppState>>, body: Bytes) -> Response {
    let form = parse_form_urlencoded(&body);
    let nonce = form.get("nonce").map(String::as_str).unwrap_or("").trim();
    let decision = form
        .get("decision")
        .map(String::as_str)
        .unwrap_or("deny")
        .trim();

    let Some(pending) = state.oauth.take_pending(nonce) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid_request", "error_description": "authorization request expired or invalid" })),
        )
            .into_response();
    };

    if decision != "approve" {
        let target = append_query_params(
            &pending.redirect_uri,
            &[
                ("error", "access_denied"),
                ("state", pending.state.as_str()),
            ],
        );
        return Redirect::to(&target).into_response();
    }

    let code = random_token(32);
    state.oauth.insert_code(
        code.clone(),
        AuthCode {
            client_id: pending.client_id,
            client_name: pending.client_name,
            redirect_uri: pending.redirect_uri.clone(),
            scope: pending.scope,
            code_challenge: pending.code_challenge,
            created_at: Instant::now(),
        },
    );

    let target = append_query_params(
        &pending.redirect_uri,
        &[("code", code.as_str()), ("state", pending.state.as_str())],
    );
    Redirect::to(&target).into_response()
}

/// Exchange a PKCE-verified authorization code for a scoped encrypted-vault Bearer token (`POST /oauth/token`).
pub async fn token_post_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let params = parse_token_params(&headers, &body);
    let grant_type = params.get("grant_type").map(String::as_str).unwrap_or("");
    if grant_type != "authorization_code" {
        return oauth_token_error(
            StatusCode::BAD_REQUEST,
            "unsupported_grant_type",
            "only authorization_code is supported",
        );
    }

    let code_str = params.get("code").map(String::as_str).unwrap_or("").trim();
    let client_id = params
        .get("client_id")
        .map(String::as_str)
        .unwrap_or("")
        .trim();
    let redirect_uri = params
        .get("redirect_uri")
        .map(String::as_str)
        .unwrap_or("")
        .trim();
    let code_verifier = params
        .get("code_verifier")
        .map(String::as_str)
        .unwrap_or("")
        .trim();

    if code_str.is_empty() || code_verifier.is_empty() {
        return oauth_token_error(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "code and code_verifier are required",
        );
    }

    let Some(entry) = state.oauth.take_code(code_str) else {
        return oauth_token_error(
            StatusCode::BAD_REQUEST,
            "invalid_grant",
            "authorization code invalid, expired, or already used",
        );
    };

    if (!client_id.is_empty() && client_id != entry.client_id)
        || (!redirect_uri.is_empty() && redirect_uri != entry.redirect_uri)
    {
        return oauth_token_error(
            StatusCode::BAD_REQUEST,
            "invalid_grant",
            "client_id or redirect_uri mismatch",
        );
    }

    if !pkce_s256_verify(code_verifier, &entry.code_challenge) {
        return oauth_token_error(
            StatusCode::BAD_REQUEST,
            "invalid_grant",
            "PKCE code_verifier failed S256 verification",
        );
    }

    let safe_label: String = entry
        .client_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.'))
        .take(32)
        .collect();
    let key_label = format!(
        "oauth: {}",
        if safe_label.trim().is_empty() {
            "mcp-client"
        } else {
            safe_label.trim()
        }
    );

    let created = match state.auth.create_key(&key_label, "*", "30d") {
        Ok(c) => c,
        Err(err) => {
            tracing::error!("OAuth token mint failed: {err}");
            return oauth_token_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "server_error",
                "failed to mint access token",
            );
        }
    };

    (
        StatusCode::OK,
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::PRAGMA, "no-cache"),
        ],
        Json(json!({
            "access_token": created.key,
            "token_type": "Bearer",
            "expires_in": TOKEN_EXPIRES_IN_SECS,
            "scope": entry.scope,
        })),
    )
        .into_response()
}

fn oauth_token_error(status: StatusCode, code: &str, desc: &str) -> Response {
    (
        status,
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::PRAGMA, "no-cache"),
        ],
        Json(json!({
            "error": code,
            "error_description": desc,
        })),
    )
        .into_response()
}

fn parse_token_params(headers: &HeaderMap, body: &[u8]) -> HashMap<String, String> {
    let is_json = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.to_ascii_lowercase().contains("application/json"));

    if is_json {
        if let Ok(Value::Object(map)) = serde_json::from_slice::<Value>(body) {
            return map
                .into_iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k, s.to_string())))
                .collect();
        }
    }
    parse_form_urlencoded(body)
}

/// Zero-dependency RFC 4648 base64url encoder without padding.
pub fn base64url_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity((input.len() * 4).div_ceil(3));
    let mut i = 0;
    while i < input.len() {
        let b0 = input[i] as u32;
        let b1 = if i + 1 < input.len() {
            input[i + 1] as u32
        } else {
            0
        };
        let b2 = if i + 2 < input.len() {
            input[i + 2] as u32
        } else {
            0
        };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(BASE64URL_ALPHABET[((n >> 18) & 0x3F) as usize] as char);
        out.push(BASE64URL_ALPHABET[((n >> 12) & 0x3F) as usize] as char);
        if i + 1 < input.len() {
            out.push(BASE64URL_ALPHABET[((n >> 6) & 0x3F) as usize] as char);
        }
        if i + 2 < input.len() {
            out.push(BASE64URL_ALPHABET[(n & 0x3F) as usize] as char);
        }
        i += 3;
    }
    out
}

/// Constant-time verification of PKCE S256 (`BASE64URL(SHA256(verifier)) == challenge`).
pub fn pkce_s256_verify(verifier: &str, challenge: &str) -> bool {
    if verifier.len() < 43 || verifier.len() > 128 {
        return false;
    }
    let digest = Sha256::digest(verifier.as_bytes());
    let computed = base64url_encode(&digest);
    computed.len() == challenge.len()
        && computed.as_bytes().ct_eq(challenge.as_bytes()).unwrap_u8() == 1
}

/// Validate that an OAuth `redirect_uri` is either `https://` or loopback `http://`.
pub fn is_allowed_redirect_uri(raw: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(raw) else {
        return false;
    };
    if parsed.fragment().is_some() {
        return false;
    }
    match parsed.scheme() {
        "https" => parsed.host_str().is_some(),
        "http" => parsed.host_str().is_some_and(|h| {
            let lower = h.trim_matches(['[', ']']).to_ascii_lowercase();
            lower == "127.0.0.1" || lower == "localhost" || lower == "::1"
        }),
        _ => false,
    }
}

fn normalize_scope(raw: &str) -> String {
    let filtered: Vec<&str> = raw
        .split_whitespace()
        .filter(|s| SCOPES_SUPPORTED.contains(s))
        .collect();
    if filtered.is_empty() {
        SCOPES_SUPPORTED.join(" ")
    } else {
        filtered.join(" ")
    }
}

fn is_blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
                || (o[0] == 100 && (64..=127).contains(&o[1]))
                || (o[0] == 192 && o[1] == 0 && o[2] == 2)
                || (o[0] == 198 && o[1] == 51 && o[2] == 100)
                || (o[0] == 203 && o[1] == 0 && o[2] == 113)
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_blocked_ip(IpAddr::V4(mapped));
            }
            let segs = v6.segments();
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (segs[0] & 0xfe00) == 0xfc00
                || (segs[0] & 0xffc0) == 0xfe80
        }
    }
}

async fn resolve_client_display_name(client_id: &str) -> String {
    let fallback = reqwest::Url::parse(client_id)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_else(|| client_id.chars().take(48).collect());

    if !client_id.starts_with("https://") {
        return fallback;
    }

    let Ok(parsed) = reqwest::Url::parse(client_id) else {
        return fallback;
    };
    let Some(host) = parsed.host_str() else {
        return fallback;
    };
    let stripped_host = host.trim_matches(['[', ']']);
    if let Ok(ip) = stripped_host.parse::<IpAddr>() {
        if is_blocked_ip(ip) {
            return fallback;
        }
    } else if stripped_host.eq_ignore_ascii_case("localhost") {
        return fallback;
    } else {
        let port = parsed.port_or_known_default().unwrap_or(443);
        let Ok(addrs) = tokio::net::lookup_host((stripped_host, port)).await else {
            return fallback;
        };
        let mut any_addr = false;
        for addr in addrs {
            any_addr = true;
            if is_blocked_ip(addr.ip()) {
                return fallback;
            }
        }
        if !any_addr {
            return fallback;
        }
    }

    let client = match reqwest::Client::builder()
        .timeout(CIMD_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("wire-daemon/", env!("CARGO_PKG_VERSION")))
        .build()
    {
        Ok(c) => c,
        Err(_) => return fallback,
    };

    let Ok(resp) = client.get(parsed).send().await else {
        return fallback;
    };
    if !resp.status().is_success() {
        return fallback;
    }
    if resp
        .content_length()
        .is_some_and(|n| n as usize > CIMD_MAX_BYTES)
    {
        return fallback;
    }
    let Ok(bytes) = resp.bytes().await else {
        return fallback;
    };
    if bytes.len() > CIMD_MAX_BYTES {
        return fallback;
    }
    if let Ok(val) = serde_json::from_slice::<Value>(&bytes) {
        if let Some(name) = val.get("client_name").and_then(Value::as_str) {
            let trimmed = name.trim();
            if !trimmed.is_empty() {
                return trimmed.chars().take(64).collect();
            }
        }
    }
    fallback
}

/// Strictly escape dynamic strings before inserting into HTML text or attributes.
pub fn html_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            _ => out.push(ch),
        }
    }
    out
}

fn render_consent_html(
    client_name: &str,
    client_id: &str,
    redirect_uri: &str,
    scope: &str,
    nonce: &str,
) -> String {
    let e_name = html_escape(client_name);
    let e_id = html_escape(client_id);
    let e_redirect = html_escape(redirect_uri);
    let e_scope = html_escape(scope);
    let e_nonce = html_escape(nonce);

    format!(
        r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8"/>
<meta name="viewport" content="width=device-width,initial-scale=1"/>
<title>Authorize MCP Client — wire</title>
<style>
  :root {{
    --bg: #050506;
    --panel: rgba(20, 20, 26, 0.86);
    --line: rgba(255, 255, 255, 0.12);
    --text: #f5f5f7;
    --muted: #9a9aa6;
    --accent: #f2b5d4;
    --accent-ink: #170a11;
    --ok: #34d399;
  }}
  * {{ box-sizing: border-box; }}
  body {{
    margin: 0;
    min-height: 100vh;
    display: grid;
    place-items: center;
    padding: 24px;
    font-family: -apple-system, BlinkMacSystemFont, "Inter", "Segoe UI", sans-serif;
    background: radial-gradient(circle at 22% 18%, rgba(242,181,212,0.14), transparent 42%), var(--bg);
    color: var(--text);
  }}
  .card {{
    width: 100%;
    max-width: 440px;
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 20px;
    padding: 28px;
    backdrop-filter: blur(22px);
    box-shadow: 0 24px 64px rgba(0, 0, 0, 0.55);
  }}
  .brand {{
    display: flex;
    align-items: center;
    gap: 10px;
    margin-bottom: 18px;
    font-weight: 600;
    letter-spacing: -0.02em;
  }}
  h1 {{ margin: 0 0 8px; font-size: 20px; letter-spacing: -0.02em; }}
  p {{ margin: 0 0 18px; color: var(--muted); font-size: 13.5px; line-height: 1.5; }}
  .meta {{
    background: rgba(255, 255, 255, 0.03);
    border: 1px solid rgba(255, 255, 255, 0.08);
    border-radius: 12px;
    padding: 12px 14px;
    margin-bottom: 20px;
    font-size: 12px;
    display: grid;
    gap: 8px;
  }}
  .row {{ display: flex; justify-content: space-between; gap: 12px; }}
  .k {{ color: var(--muted); flex-shrink: 0; }}
  .v {{ color: var(--text); text-align: right; word-break: break-all; font-family: ui-monospace, SFMono-Regular, Menlo, monospace; }}
  .actions {{ display: flex; gap: 10px; }}
  button {{
    flex: 1;
    height: 40px;
    border-radius: 999px;
    font-weight: 600;
    font-size: 13.5px;
    cursor: pointer;
    border: 1px solid var(--line);
    transition: transform 0.12s ease, opacity 0.12s ease;
  }}
  button:active {{ transform: scale(0.98); }}
  .deny {{ background: rgba(255,255,255,0.05); color: var(--text); }}
  .allow {{ background: var(--accent); color: var(--accent-ink); border-color: transparent; }}
  .note {{ margin-top: 14px; font-size: 11.5px; color: var(--muted); text-align: center; }}
</style>
</head>
<body>
  <main class="card">
    <div class="brand">
      <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" width="26" height="26" fill="none">
        <rect width="64" height="64" rx="14" fill="#050506"/>
        <rect x="0.75" y="0.75" width="62.5" height="62.5" rx="13.25" stroke="rgba(255,255,255,0.16)" stroke-width="1.5"/>
        <path d="M12 10V40L20 48L32 36L44 48L52 40V28" stroke="#FFFFFF" stroke-width="8" stroke-miterlimit="8"/>
        <circle cx="52" cy="15.5" r="5.5" fill="#F2B5D4"/>
      </svg>
      <span>wire</span>
    </div>
    <h1>Authorize {e_name}</h1>
    <p>This MCP client is requesting permission to connect to your local wire engine using OAuth 2.1 with PKCE.</p>
    <div class="meta">
      <div class="row"><span class="k">Client ID</span><span class="v">{e_id}</span></div>
      <div class="row"><span class="k">Redirect</span><span class="v">{e_redirect}</span></div>
      <div class="row"><span class="k">Scopes</span><span class="v">{e_scope}</span></div>
    </div>
    <form method="post" action="/oauth/authorize/decision">
      <input type="hidden" name="nonce" value="{e_nonce}"/>
      <div class="actions">
        <button class="deny" type="submit" name="decision" value="deny">Deny</button>
        <button class="allow" type="submit" name="decision" value="approve">Authorize</button>
      </div>
    </form>
    <div class="note">Issues a 30-day scoped token stored in your encrypted wire vault. You can revoke it anytime in Keys.</div>
  </main>
</body>
</html>"##
    )
}

fn random_token(num_bytes: usize) -> String {
    let mut buf = vec![0_u8; num_bytes];
    OsRng.fill_bytes(&mut buf);
    base64url_encode(&buf)
}

fn parse_form_urlencoded(body: &[u8]) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(text) = std::str::from_utf8(body) else {
        return map;
    };
    for pair in text.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k_raw, v_raw) = pair.split_once('=').unwrap_or((pair, ""));
        let k = percent_decode_form(k_raw);
        let v = percent_decode_form(v_raw);
        if !k.is_empty() {
            map.insert(k, v);
        }
    }
    map
}

fn percent_decode_form(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(bytes[i]);
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn append_query_params(base: &str, params: &[(&str, &str)]) -> String {
    if let Ok(mut url) = reqwest::Url::parse(base) {
        {
            let mut pairs = url.query_pairs_mut();
            for (k, v) in params {
                if !v.is_empty() {
                    pairs.append_pair(k, v);
                }
            }
        }
        return url.into();
    }
    base.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_s256_roundtrip_and_rejects_mismatch() {
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let digest = Sha256::digest(verifier.as_bytes());
        let challenge = base64url_encode(&digest);
        assert!(pkce_s256_verify(verifier, &challenge));
        assert!(!pkce_s256_verify(
            "wrong_verifier_value_that_is_at_least_43_chars_long",
            &challenge
        ));
    }

    #[test]
    fn derives_origin_safely_from_headers() {
        let mut h = HeaderMap::new();
        h.insert("x-forwarded-proto", "https".parse().unwrap());
        h.insert("x-forwarded-host", "wire.example.com".parse().unwrap());
        assert_eq!(derive_public_origin(&h, 55555), "https://wire.example.com");

        let mut bad = HeaderMap::new();
        bad.insert("x-forwarded-proto", "javascript".parse().unwrap());
        bad.insert("x-forwarded-host", "evil.com/path".parse().unwrap());
        assert_eq!(derive_public_origin(&bad, 55555), "http://127.0.0.1:55555");
    }

    #[test]
    fn validates_redirect_uris_and_blocks_private_ips() {
        assert!(is_allowed_redirect_uri("https://claude.ai/oauth/callback"));
        assert!(is_allowed_redirect_uri("http://127.0.0.1:8787/cb"));
        assert!(is_allowed_redirect_uri("http://localhost:3000/callback"));
        assert!(!is_allowed_redirect_uri("http://evil.example/cb"));
        assert!(!is_allowed_redirect_uri("javascript:alert(1)"));
        assert!(!is_allowed_redirect_uri("https://example.com/cb#frag"));

        assert!(is_blocked_ip("127.0.0.1".parse().unwrap()));
        assert!(is_blocked_ip("169.254.169.254".parse().unwrap()));
        assert!(is_blocked_ip("10.0.0.1".parse().unwrap()));
        assert!(!is_blocked_ip("93.184.216.34".parse().unwrap()));
    }

    #[test]
    fn escapes_html_and_decodes_form_values() {
        assert_eq!(
            html_escape("<script>\"x\"&'y'</script>"),
            "&lt;script&gt;&quot;x&quot;&amp;&#x27;y&#x27;&lt;/script&gt;"
        );
        let parsed = parse_form_urlencoded(b"decision=approve&nonce=abc%2B123&note=hello+world");
        assert_eq!(parsed.get("decision").map(String::as_str), Some("approve"));
        assert_eq!(parsed.get("nonce").map(String::as_str), Some("abc+123"));
        assert_eq!(parsed.get("note").map(String::as_str), Some("hello world"));
    }
}
