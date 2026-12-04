use crate::auth::{BrowserChoice, Credentials};
use crate::error::{BardError, Result};
use aes::Aes128;
use cbc::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
use chrono::Utc;
use pbkdf2::pbkdf2_hmac;
use rusqlite::{Connection, OpenFlags};
use sha1::Sha1;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

type Aes128CbcDec = cbc::Decryptor<Aes128>;

pub fn import_from_browser(choice: BrowserChoice) -> Result<Credentials> {
    import_browser_candidates(choice)?
        .into_iter()
        .next()
        .ok_or_else(|| BardError::BrowserImport("no logged-in browser session found".into()))
}

/// Return all candidate browser credential sets in priority order (for auto-fallback validation).
pub fn import_browser_candidates(choice: BrowserChoice) -> Result<Vec<Credentials>> {
    let candidates: Vec<BrowserChoice> = match choice {
        BrowserChoice::Auto => vec![
            BrowserChoice::Orca,
            BrowserChoice::Firefox,
            BrowserChoice::Chrome,
            BrowserChoice::Brave,
            BrowserChoice::Chromium,
        ],
        single => vec![single],
    };

    let mut found = Vec::new();
    let mut errors = Vec::new();
    for browser in candidates {
        match import_specific(browser) {
            Ok(creds) if creds.has_required() => found.push(creds),
            Ok(_) => errors.push(format!("{browser:?}: no __Secure-1PSID cookie found")),
            Err(e) => errors.push(format!("{browser:?}: {e}")),
        }
    }

    if found.is_empty() {
        return Err(BardError::BrowserImport(format!(
            "could not find a logged-in Google/Gemini session in any browser.\nDetails:\n  - {}",
            errors.join("\n  - ")
        )));
    }
    Ok(found)
}

fn import_specific(browser: BrowserChoice) -> Result<Credentials> {
    match browser {
        BrowserChoice::Firefox => import_firefox(),
        BrowserChoice::Orca => {
            let path = home_join(".config/orca/Partitions/orca-browser/Cookies")?;
            import_chromium_db(&path, "orca-browser")
        }
        BrowserChoice::Chrome => {
            let paths = [
                ".config/google-chrome/Default/Cookies",
                ".config/google-chrome/Profile 1/Cookies",
                ".var/app/com.google.Chrome/config/google-chrome/Default/Cookies",
            ];
            import_first_chromium(&paths, "chrome")
        }
        BrowserChoice::Brave => {
            let paths = [
                ".config/BraveSoftware/Brave-Browser/Default/Cookies",
                ".var/app/com.brave.Browser/config/BraveSoftware/Brave-Browser/Default/Cookies",
            ];
            import_first_chromium(&paths, "brave")
        }
        BrowserChoice::Chromium => {
            let paths = [
                ".config/chromium/Default/Cookies",
                ".var/app/org.chromium.Chromium/config/chromium/Default/Cookies",
            ];
            import_first_chromium(&paths, "chromium")
        }
        BrowserChoice::Auto => unreachable!(),
    }
}

fn home_join(rel: &str) -> Result<PathBuf> {
    let home = dirs::home_dir()
        .ok_or_else(|| BardError::BrowserImport("could not determine home directory".into()))?;
    Ok(home.join(rel))
}

fn copy_sqlite_to_temp(db_path: &Path) -> Result<(TempDir, PathBuf)> {
    if !db_path.exists() {
        return Err(BardError::BrowserImport(format!(
            "cookie database not found at {}",
            db_path.display()
        )));
    }
    let dir = TempDir::new()?;
    let dst = dir.path().join("cookies.db");
    fs::copy(db_path, &dst)?;
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut os = db_path.as_os_str().to_os_string();
        os.push(suffix);
        let sidecar = PathBuf::from(os);
        if sidecar.exists() {
            let mut dst_os = dst.as_os_str().to_os_string();
            dst_os.push(suffix);
            let _ = fs::copy(&sidecar, PathBuf::from(dst_os));
        }
    }
    Ok((dir, dst))
}

fn import_firefox() -> Result<Credentials> {
    let home = dirs::home_dir()
        .ok_or_else(|| BardError::BrowserImport("could not determine home directory".into()))?;

    let roots = [
        home.join(".config/mozilla/firefox"),
        home.join(".mozilla/firefox"),
        home.join(".var/app/org.mozilla.firefox/.mozilla/firefox"),
    ];

    let mut dbs: Vec<(PathBuf, std::time::SystemTime)> = Vec::new();
    for root in roots {
        if !root.is_dir() {
            continue;
        }
        if let Ok(entries) = fs::read_dir(&root) {
            for entry in entries.flatten() {
                let p = entry.path().join("cookies.sqlite");
                if p.is_file() {
                    let mtime = p
                        .metadata()
                        .and_then(|m| m.modified())
                        .unwrap_or(std::time::UNIX_EPOCH);
                    dbs.push((p, mtime));
                }
            }
        }
    }

    // Prefer most recently modified Firefox profile
    dbs.sort_by(|a, b| b.1.cmp(&a.1));

    for (db_path, _) in dbs {
        let (_tmp, copy_path) = copy_sqlite_to_temp(&db_path)?;
        let conn = Connection::open_with_flags(&copy_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|e| BardError::BrowserImport(format!("sqlite error: {e}")))?;

        let mut stmt = conn
            .prepare(
                "SELECT host, name, value FROM moz_cookies WHERE host LIKE '%google.com' ORDER BY lastAccessed ASC",
            )
            .map_err(|e| BardError::BrowserImport(format!("sqlite query error: {e}")))?;

        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(|e| BardError::BrowserImport(format!("sqlite map error: {e}")))?;

        let mut cookies = BTreeMap::new();
        for row in rows.flatten() {
            let (host, name, value) = row;
            if value.is_empty() {
                continue;
            }
            // Prefer exact gemini.google.com or .google.com
            if !cookies.contains_key(&name) || host == "gemini.google.com" || host == ".google.com" {
                cookies.insert(name, value);
            }
        }

        if cookies.contains_key("__Secure-1PSID") {
            let profile_name = db_path
                .parent()
                .and_then(|p| p.file_name())
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "default".into());
            return Ok(Credentials {
                cookies,
                source: format!("firefox:{profile_name}"),
                updated_at: Utc::now(),
            });
        }
    }

    Err(BardError::BrowserImport(
        "no Firefox profile with Google session cookies found".into(),
    ))
}

fn import_first_chromium(rel_paths: &[&str], label: &str) -> Result<Credentials> {
    let mut last_err = None;
    for rel in rel_paths {
        let path = home_join(rel)?;
        if !path.exists() {
            continue;
        }
        match import_chromium_db(&path, label) {
            Ok(creds) if creds.has_required() => return Ok(creds),
            Ok(_) => {
                last_err = Some(BardError::BrowserImport(format!(
                    "{label}: database exists at {} but has no readable __Secure-1PSID",
                    path.display()
                )));
            }
            Err(e) => last_err = Some(e),
        }
    }
    Err(last_err.unwrap_or_else(|| {
        BardError::BrowserImport(format!("{label}: cookie database not found"))
    }))
}

fn import_chromium_db(db_path: &Path, label: &str) -> Result<Credentials> {
    let (_tmp, copy_path) = copy_sqlite_to_temp(db_path)?;
    let conn = Connection::open_with_flags(&copy_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| BardError::BrowserImport(format!("sqlite error: {e}")))?;

    let mut stmt = conn
        .prepare(
            "SELECT host_key, name, value, encrypted_value FROM cookies WHERE host_key LIKE '%google.com'",
        )
        .map_err(|e| BardError::BrowserImport(format!("sqlite query error: {e}")))?;

    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Vec<u8>>(3)?,
            ))
        })
        .map_err(|e| BardError::BrowserImport(format!("sqlite map error: {e}")))?;

    let mut cookies = BTreeMap::new();
    for row in rows.flatten() {
        let (host, name, value, encrypted) = row;
        let decoded = if !value.is_empty() {
            Some(value)
        } else if !encrypted.is_empty() {
            decrypt_chromium_linux_v10(&encrypted)
        } else {
            None
        };

        if let Some(val) = decoded {
            if !val.is_empty()
                && (!cookies.contains_key(&name)
                    || host == "gemini.google.com"
                    || host == ".google.com")
            {
                cookies.insert(name, val);
            }
        }
    }

    Ok(Credentials {
        cookies,
        source: label.to_string(),
        updated_at: Utc::now(),
    })
}

/// Decrypt Chromium Linux `v10` cookies (PBKDF2-HMAC-SHA1("peanuts", "saltysalt", 1, 16), AES-128-CBC, IV = 16x ' ').
fn decrypt_chromium_linux_v10(encrypted: &[u8]) -> Option<String> {
    if encrypted.len() <= 3 || &encrypted[..3] != b"v10" {
        return None;
    }
    let mut key = [0u8; 16];
    pbkdf2_hmac::<Sha1>(b"peanuts", b"saltysalt", 1, &mut key);
    let iv = [b' '; 16];
    let mut buf = encrypted[3..].to_vec();
    let pt = Aes128CbcDec::new(&key.into(), &iv.into())
        .decrypt_padded_mut::<Pkcs7>(&mut buf)
        .ok()?;

    // Newer Chromium prefixes decrypted cookies with a 32-byte SHA-256 domain hash.
    if let Ok(s) = std::str::from_utf8(pt) {
        if s.chars().all(|c| !c.is_control()) {
            return Some(s.to_string());
        }
    }
    if pt.len() > 32 {
        if let Ok(s) = std::str::from_utf8(&pt[32..]) {
            if s.chars().all(|c| !c.is_control()) {
                return Some(s.to_string());
            }
        }
    }
    None
}
