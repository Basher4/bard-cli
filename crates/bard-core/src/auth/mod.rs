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
        }
    }

    pub fn cookie_header(&self) -> String {
        self.cookies
            .iter()
            .filter(|(k, v)| {
                !k.is_empty()
                    && !v.is_empty()
                    && k.bytes().all(|b| b > 32 && b < 127 && b != b';' && b != b'=')
                    && v.bytes().all(|b| b >= 32 && b < 127 && b != b';')
            })
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("; ")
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
