pub mod browser;

use crate::config::credentials_path;
use crate::error::{BardError, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserChoice {
    Auto,
    Firefox,
    Orca,
    Chrome,
    Chromium,
    Brave,
}

impl BrowserChoice {
    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "firefox" | "ff" => Ok(Self::Firefox),
            "orca" => Ok(Self::Orca),
            "chrome" | "google-chrome" => Ok(Self::Chrome),
            "chromium" => Ok(Self::Chromium),
            "brave" => Ok(Self::Brave),
            other => Err(BardError::Config(format!(
                "unknown browser '{other}' (supported: auto, firefox, orca, chrome, chromium, brave)"
            ))),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Credentials {
    pub cookies: BTreeMap<String, String>,
    pub source: String,
    pub updated_at: DateTime<Utc>,
    #[serde(default)]
    pub last_rotated_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub rotate_interval_secs: Option<u64>,
}

impl Credentials {
    pub fn from_cookie_header(header: &str, source: impl Into<String>) -> Result<Self> {
        let mut cookies = BTreeMap::new();
        for part in header.split(';') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            if let Some((k, v)) = part.split_once('=') {
                let k = k.trim();
                let v = v.trim();
                if !k.is_empty() {
                    cookies.insert(k.to_string(), v.to_string());
                }
            }
        }
        if !cookies.contains_key("__Secure-1PSID") {
            return Err(BardError::BrowserImport(
                "cookie header does not contain __Secure-1PSID".into(),
            ));
        }
        Ok(Self {
            cookies,
            source: source.into(),
            updated_at: Utc::now(),
            last_rotated_at: None,
            rotate_interval_secs: None,
        })
    }

    pub fn from_psid(psid: String, psidts: Option<String>, source: impl Into<String>) -> Self {
        let mut cookies = BTreeMap::new();
        cookies.insert("__Secure-1PSID".to_string(), psid);
        if let Some(ts) = psidts {
            if !ts.is_empty() {
                cookies.insert("__Secure-1PSIDTS".to_string(), ts);
            }
        }
        Self {
            cookies,
            source: source.into(),
            updated_at: Utc::now(),
            last_rotated_at: None,
            rotate_interval_secs: None,
        }
    }

    /// True if enough time has elapsed since the last cookie rotation/import
    /// to proactively refresh `__Secure-1PSIDTS` via `accounts.google.com/RotateCookies`.
    pub fn needs_rotation(&self) -> bool {
        let reference = self.last_rotated_at.unwrap_or(self.updated_at);
        let interval = self.rotate_interval_secs.unwrap_or(600);
        let threshold = interval.saturating_sub(60).clamp(180, 900) as i64;
        Utc::now().signed_duration_since(reference).num_seconds() >= threshold
    }

    /// Recommended background rotation interval in seconds (Google `identity.hfcr` minus margin).
    pub fn rotation_interval_secs(&self) -> u64 {
        self.rotate_interval_secs
            .unwrap_or(600)
            .saturating_sub(60)
            .clamp(300, 900)
    }

    /// Parse the browser family from `self.source` (e.g. `"firefox:..."` -> `Some(BrowserChoice::Firefox)`).
    pub fn browser_source(&self) -> Option<BrowserChoice> {
        let prefix = self.source.split(':').next()?;
        match prefix {
            "firefox" => Some(BrowserChoice::Firefox),
            "chrome" => Some(BrowserChoice::Chrome),
            "brave" => Some(BrowserChoice::Brave),
            "chromium" => Some(BrowserChoice::Chromium),
            "orca" => Some(BrowserChoice::Orca),
            _ => None,
        }
    }

    /// Merge raw `Set-Cookie` header strings into this credential jar.
    /// Returns `true` if any cookie value changed.
    pub fn merge_set_cookie_headers<'a, I>(&mut self, headers: I) -> bool
    where
        I: IntoIterator<Item = &'a str>,
    {
        let mut updated = false;
        for raw in headers {
            if let Some(pair) = raw.split(';').next() {
                if let Some((k, v)) = pair.split_once('=') {
                    let k = k.trim();
                    let v = v.trim();
                    if !k.is_empty()
                        && !v.is_empty()
                        && self.cookies.get(k).map(|c| c.as_str()) != Some(v)
                    {
                        self.cookies.insert(k.to_string(), v.to_string());
                        updated = true;
                    }
                }
            }
        }
        if updated {
            self.updated_at = Utc::now();
        }
        updated
    }

    pub fn cookie_header(&self) -> String {
        self.cookies
            .iter()
            .filter(|(k, v)| is_valid_cookie_kv(k, v))
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// Slimmer cookie header scoped for `gemini.google.com`, excluding
    /// `accounts.google.com`-only cookies (`__Host-*`, `LSID`, `COMPASS`, etc.)
    /// that bloat outbound headers and can cause edge rejections or stalls.
    pub fn gemini_cookie_header(&self) -> String {
        const GEMINI_COOKIES: &[&str] = &[
            "__Secure-1PSID",
            "__Secure-1PSIDTS",
            "__Secure-1PSIDCC",
            "__Secure-3PSID",
            "__Secure-3PSIDTS",
            "__Secure-3PSIDCC",
            "__Secure-1PAPISID",
            "__Secure-3PAPISID",
            "SID",
            "HSID",
            "SSID",
            "APISID",
            "SAPISID",
            "SIDCC",
            "OSID",
            "__Secure-OSID",
            "SOCS",
            "AEC",
        ];

        let filtered: Vec<String> = self
            .cookies
            .iter()
            .filter(|(k, v)| {
                is_valid_cookie_kv(k, v) && GEMINI_COOKIES.contains(&k.as_str())
            })
            .map(|(k, v)| format!("{k}={v}"))
            .collect();

        if filtered.is_empty() {
            self.cookie_header()
        } else {
            filtered.join("; ")
        }
    }

    pub fn has_required(&self) -> bool {
        self.cookies.contains_key("__Secure-1PSID")
    }

    /// Resolve credentials: env vars first, then saved credentials file.
    pub fn load() -> Result<Self> {
        if let Ok(header) = std::env::var("BARD_COOKIE") {
            if !header.trim().is_empty() {
                return Self::from_cookie_header(&header, "env:BARD_COOKIE");
            }
        }
        if let Ok(psid) = std::env::var("BARD_1PSID") {
            if !psid.trim().is_empty() {
                let psidts = std::env::var("BARD_1PSIDTS").ok();
                return Ok(Self::from_psid(psid.trim().to_string(), psidts, "env:BARD_1PSID"));
            }
        }
        let path = credentials_path()?;
        if !path.exists() {
            return Err(BardError::NotAuthenticated);
        }
        let raw = fs::read_to_string(&path)?;
        let creds: Self = serde_json::from_str(&raw)?;
        if !creds.has_required() {
            return Err(BardError::SessionExpired);
        }
        Ok(creds)
    }

    pub fn save(&self) -> Result<()> {
        let path = credentials_path()?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)?;
        fs::write(&path, json)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = fs::Permissions::from_mode(0o600);
            let _ = fs::set_permissions(&path, perms);
        }
        Ok(())
    }

    pub fn clear() -> Result<bool> {
        let path = credentials_path()?;
        if path.exists() {
            fs::remove_file(path)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }
}

fn is_valid_cookie_kv(k: &str, v: &str) -> bool {
    !k.is_empty()
        && !v.is_empty()
        && k.bytes()
            .all(|b| b > 32 && b < 127 && b != b';' && b != b'=')
        && v.bytes().all(|b| b >= 32 && b < 127 && b != b';')
}
