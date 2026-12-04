pub mod stream;
pub mod upload;

use crate::auth::Credentials;
use crate::error::{BardError, Result};
use regex::Regex;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{HeaderMap, HeaderValue, CONTENT_TYPE, COOKIE, ORIGIN, REFERER, USER_AGENT};
use serde_json::Value;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Duration, Instant};

pub const GEMINI_BASE: &str = "https://gemini.google.com";
pub const BATCHEXECUTE_URL: &str = "https://gemini.google.com/_/BardChatUi/data/batchexecute";
pub const STREAM_GENERATE_URL: &str =
    "https://gemini.google.com/_/BardChatUi/data/assistant.lamda.BardFrontendService/StreamGenerate";
pub const UPLOAD_URL: &str = "https://content-push.googleapis.com/upload";
pub const ROTATE_COOKIES_URL: &str = "https://accounts.google.com/RotateCookies";
pub const DEFAULT_UA: &str =
    "Mozilla/5.0 (X11; Linux x86_64; rv:132.0) Gecko/20100101 Firefox/132.0";

static REQ_COUNTER: AtomicU64 = AtomicU64::new(100_000);

pub fn next_reqid() -> u64 {
    REQ_COUNTER.fetch_add(100_000, Ordering::Relaxed)
}

#[derive(Debug, Clone)]
pub struct SessionTokens {
    pub at: String,
    pub bl: String,
    pub fsid: String,
    pub email: Option<String>,
    pub user_id: Option<String>,
}

static DNS_CACHE: OnceLock<RwLock<HashMap<String, (Instant, Vec<SocketAddr>)>>> = OnceLock::new();

fn dns_cache() -> &'static RwLock<HashMap<String, (Instant, Vec<SocketAddr>)>> {
    DNS_CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn clear_dns_cache() {
    if let Ok(mut map) = dns_cache().write() {
        map.clear();
    }
}

/// Parallel Happy-Eyeballs DNS resolver that races TCP handshakes across all
/// resolved IPv4 addresses and pins the fastest healthy edge IP.
///
/// Prevents 3-12s (or multi-minute) stalls when Google returns a dead or
/// blackholed edge IP first in `getaddrinfo()`.
struct FastestIpResolver;

impl Resolve for FastestIpResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            // Fast path: 5-minute cache of proven-healthy IP order
            if let Ok(map) = dns_cache().read() {
                if let Some((at, addrs)) = map.get(&host) {
                    if at.elapsed() < Duration::from_secs(300) && !addrs.is_empty() {
                        let out: Addrs = Box::new(addrs.clone().into_iter());
                        return Ok(out);
                    }
                }
            }

            let raw: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 443))
                .await
                .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { Box::new(e) })?
                .collect();

            // Prefer IPv4 addresses (deduplicated); fall back to all addresses if IPv6-only
            let mut v4: Vec<SocketAddr> = Vec::new();
            for addr in &raw {
                if addr.is_ipv4() && !v4.contains(addr) {
                    v4.push(*addr);
                }
            }
            let candidates = if v4.is_empty() { raw } else { v4 };

            let sorted = if candidates.len() > 1 {
                race_fastest_ip(candidates).await
            } else {
                candidates
            };

            if !sorted.is_empty() {
                if let Ok(mut map) = dns_cache().write() {
                    map.insert(host, (Instant::now(), sorted.clone()));
                }
            }

            let out: Addrs = Box::new(sorted.into_iter());
            Ok(out)
        })
    }
}

async fn race_fastest_ip(candidates: Vec<SocketAddr>) -> Vec<SocketAddr> {
    let mut set = tokio::task::JoinSet::new();
    for addr in &candidates {
        let a = *addr;
        set.spawn(async move {
            tokio::time::timeout(Duration::from_millis(1500), tokio::net::TcpStream::connect(a))
                .await
                .ok()
                .and_then(|r| r.ok())
                .map(|_| a)
        });
    }

    let mut winner = None;
    while let Some(res) = set.join_next().await {
        if let Ok(Some(addr)) = res {
            winner = Some(addr);
            set.abort_all();
            break;
        }
    }

    let Some(best) = winner else {
        return candidates;
    };

    let mut ordered = Vec::with_capacity(candidates.len());
    ordered.push(best);
    for a in candidates {
        if a != best {
            ordered.push(a);
        }
    }
    ordered
}

pub fn build_http_client(timeout_secs: u64) -> Result<reqwest::Client> {
    let resolver = Arc::new(FastestIpResolver);
    let builder = reqwest::Client::builder()
        .http1_only()
        .dns_resolver(resolver.clone())
        .pool_max_idle_per_host(4)
        .pool_idle_timeout(Some(Duration::from_secs(20)))
        .tcp_keepalive(Some(Duration::from_secs(20)))
        .connect_timeout(Duration::from_secs(3))
        .read_timeout(Duration::from_secs(timeout_secs))
        .local_address(IpAddr::V4(Ipv4Addr::UNSPECIFIED))
        .user_agent(DEFAULT_UA);

    match builder.build() {
        Ok(c) => Ok(c),
        Err(_) => Ok(reqwest::Client::builder()
            .http1_only()
            .dns_resolver(resolver)
            .pool_max_idle_per_host(4)
            .pool_idle_timeout(Some(Duration::from_secs(20)))
            .tcp_keepalive(Some(Duration::from_secs(20)))
            .connect_timeout(Duration::from_secs(3))
            .read_timeout(Duration::from_secs(timeout_secs))
            .user_agent(DEFAULT_UA)
            .build()?),
    }
}

/// Retry an HTTP request closure ONLY on fast connect errors (never retrying
/// long read timeouts on non-idempotent streaming requests).
pub async fn send_with_retry<F, Fut>(mut make_req: F) -> Result<reqwest::Response>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = std::result::Result<reqwest::Response, reqwest::Error>>,
{
    let mut attempt = 0;
    loop {
        attempt += 1;
        match make_req().await {
            Ok(resp) => return Ok(resp),
            Err(err) if attempt < 3 && err.is_connect() => {
                clear_dns_cache();
                tokio::time::sleep(Duration::from_millis(100 * attempt as u64)).await;
            }
            Err(err) => return Err(BardError::Http(err)),
        }
    }
}

pub fn base_headers(creds: &Credentials) -> Result<HeaderMap> {
    let mut headers = HeaderMap::new();
    headers.insert(
        COOKIE,
        HeaderValue::from_str(&creds.gemini_cookie_header())
            .map_err(|e| BardError::Protocol(format!("invalid cookie header: {e}")))?,
    );
    headers.insert(USER_AGENT, HeaderValue::from_static(DEFAULT_UA));
    headers.insert(ORIGIN, HeaderValue::from_static(GEMINI_BASE));
    headers.insert(REFERER, HeaderValue::from_static("https://gemini.google.com/"));
    Ok(headers)
}

#[derive(Debug, Clone)]
pub struct RotateOutcome {
    /// Whether any cookies were updated by `Set-Cookie`.
    pub cookies_updated: bool,
    /// Server-recommended rotation cadence (`identity.hfcr`, typically 600s).
    pub interval_secs: Option<u64>,
    /// True if Google returned HTTP 429 (cooldown still active — cookies recently rotated).
    pub rate_limited: bool,
}

/// Rotate Google's short-lived `__Secure-1PSIDTS` / `__Secure-1PSIDCC` / `SIDCC`
/// cookies using `POST https://accounts.google.com/RotateCookies`, matching the
/// background `RotateCookiesPage` heartbeat run by Gemini Web in the browser.
pub async fn rotate_cookies(
    http: &reqwest::Client,
    creds: &mut Credentials,
) -> Result<RotateOutcome> {
    let mut headers = HeaderMap::new();
    headers.insert(
        COOKIE,
        HeaderValue::from_str(&creds.cookie_header())
            .map_err(|e| BardError::Protocol(format!("invalid cookie header: {e}")))?,
    );
    headers.insert(USER_AGENT, HeaderValue::from_static(DEFAULT_UA));
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    headers.insert(
        ORIGIN,
        HeaderValue::from_static("https://accounts.google.com"),
    );
    headers.insert(
        REFERER,
        HeaderValue::from_static("https://accounts.google.com/"),
    );

    let resp = send_with_retry(|| {
        http.post(ROTATE_COOKIES_URL)
            .headers(headers.clone())
            .body("[000,\"-0000000000000000000\"]")
            .send()
    })
    .await?;

    let status = resp.status();
    let set_cookie_strs: Vec<String> = resp
        .headers()
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok().map(|s| s.to_string()))
        .collect();
    let cookies_updated =
        creds.merge_set_cookie_headers(set_cookie_strs.iter().map(|s| s.as_str()));

    let body = resp.text().await.unwrap_or_default();
    let interval_secs = parse_hfcr_interval(&body);

    if status.as_u16() == 401 || status.as_u16() == 403 {
        return Err(BardError::SessionExpired);
    }

    let rate_limited = status.as_u16() == 429;
    if !status.is_success() && !rate_limited {
        return Err(BardError::Protocol(format!(
            "RotateCookies returned HTTP {status}"
        )));
    }

    creds.last_rotated_at = Some(chrono::Utc::now());
    if let Some(secs) = interval_secs {
        creds.rotate_interval_secs = Some(secs);
    }
    if !creds.source.starts_with("env:") {
        let _ = creds.save();
    }

    Ok(RotateOutcome {
        cookies_updated,
        interval_secs,
        rate_limited,
    })
}

fn parse_hfcr_interval(body: &str) -> Option<u64> {
    for line in body.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with("[[") {
            continue;
        }
        if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(trimmed) {
            for item in items {
                if let Some(arr) = item.as_array() {
                    if arr.first().and_then(|v| v.as_str()) == Some("identity.hfcr") {
                        if let Some(secs) = arr.get(1).and_then(|v| v.as_u64()) {
                            return Some(secs);
                        }
                    }
                }
            }
        }
    }
    None
}

/// Fetch `https://gemini.google.com/app` and extract `SNlM0e`, `cfb2h`, `FdrFJe`, and account metadata.
/// Also merges any rotated `Set-Cookie` values back into `creds`.
pub async fn bootstrap_session(
    http: &reqwest::Client,
    creds: &mut Credentials,
) -> Result<SessionTokens> {
    let headers = base_headers(creds)?;
    let url = format!("{GEMINI_BASE}/app");
    let resp = send_with_retry(|| http.get(&url).headers(headers.clone()).send()).await?;

    if !resp.status().is_success() {
        return Err(BardError::SessionExpired);
    }

    let set_cookie_strs: Vec<String> = resp
        .headers()
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok().map(|s| s.to_string()))
        .collect();
    let updated_cookies =
        creds.merge_set_cookie_headers(set_cookie_strs.iter().map(|s| s.as_str()));
    if updated_cookies && !creds.source.starts_with("env:") {
        let _ = creds.save();
    }

    let html = resp.text().await?;
    let at = extract_wiz(&html, "SNlM0e").ok_or(BardError::SessionExpired)?;
    let bl = extract_wiz(&html, "cfb2h")
        .unwrap_or_else(|| "boq_gemini-web-uiserver_20261203.15_p0".to_string());
    let fsid = extract_wiz(&html, "FdrFJe").unwrap_or_default();
    let email = extract_wiz(&html, "oPEP7c");
    let user_id = extract_wiz(&html, "S06Grb");

    Ok(SessionTokens {
        at,
        bl,
        fsid,
        email,
        user_id,
    })
}

fn extract_wiz(html: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\":\"");
    let start = html.find(&needle)? + needle.len();
    let rest = &html[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

/// Execute a single `batchexecute` RPC and return the decoded inner JSON payload(s).
pub async fn batchexecute(
    http: &reqwest::Client,
    creds: &Credentials,
    tokens: &SessionTokens,
    locale: &str,
    rpcid: &str,
    payload_json: &str,
) -> Result<Vec<Value>> {
    let url = reqwest::Url::parse_with_params(
        BATCHEXECUTE_URL,
        &[
            ("rpcids", rpcid),
            ("source-path", "/app"),
            ("bl", tokens.bl.as_str()),
            ("f.sid", tokens.fsid.as_str()),
            ("hl", locale),
            ("_reqid", &next_reqid().to_string()),
            ("rt", "c"),
        ],
    )
    .map_err(|e| BardError::Protocol(format!("invalid url: {e}")))?;

    let f_req = serde_json::to_string(&serde_json::json!([[[rpcid, payload_json, null, "generic"]]]))?;

    let mut headers = base_headers(creds)?;
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/x-www-form-urlencoded;charset=utf-8"),
    );
    headers.insert("x-same-domain", HeaderValue::from_static("1"));

    let form_body = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("f.req", &f_req)
        .append_pair("at", &tokens.at)
        .finish();

    let resp = send_with_retry(|| {
        http.post(url.clone())
            .headers(headers.clone())
            .body(form_body.clone())
            .send()
    })
    .await?;

    let status = resp.status();
    let body = resp.text().await?;
    if status.as_u16() == 401 || status.as_u16() == 403 {
        return Err(BardError::SessionExpired);
    }
    if !status.is_success() {
        return Err(BardError::Protocol(format!(
            "batchexecute {rpcid} returned HTTP {status}"
        )));
    }

    let frames = parse_wrb_frames(&body);
    if frames.is_empty() {
        // Check for server error frame `["er", ...]`
        if body.contains("[\"er\",") {
            return Err(BardError::Protocol(format!(
                "RPC {rpcid} returned an error response"
            )));
        }
        return Ok(Vec::new());
    }
    Ok(frames.into_iter().map(|(_, v)| v).collect())
}

/// Extract all `("wrb.fr", rpc_id, parsed_inner_json)` entries from a Gemini wire response.
pub fn parse_wrb_frames(text: &str) -> Vec<(Option<String>, Value)> {
    let mut out = Vec::new();
    for line in text.lines() {
        parse_wrb_line(line, &mut out);
    }
    out
}

pub fn parse_wrb_line(line: &str, out: &mut Vec<(Option<String>, Value)>) {
    let trimmed = line.trim();
    if !trimmed.starts_with("[[") {
        return;
    }
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(trimmed) else {
        return;
    };
    for item in items {
        let Some(arr) = item.as_array() else {
            continue;
        };
        if arr.len() < 3 || arr[0].as_str() != Some("wrb.fr") {
            continue;
        }
        let rpc_id = arr[1].as_str().map(|s| s.to_string());
        if let Some(inner_str) = arr[2].as_str() {
            if let Ok(inner_val) = serde_json::from_str::<Value>(inner_str) {
                out.push((rpc_id, inner_val));
            }
        }
    }
}

/// Helper to clean up Gemini's unrendered `[cite: ...]` tags if desired or detect URLs.
pub fn url_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"https?://[^\s\)\]>]+").expect("valid regex"))
}
