use crate::auth::{BrowserChoice, Credentials};
use crate::error::{BardError, Result};
use aes::Aes128;
use cbc::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
use chrono::Utc;
use pbkdf2::pbkdf2_hmac;
use rusqlite::{Connection, OpenFlags};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

type Aes128CbcDec = cbc::Decryptor<Aes128>;

#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
struct ChromiumBrowserSpec {
    label: &'static str,
    secret_service_app: &'static str,
    kwallet_folder: &'static str,
    kwallet_entry: &'static str,
    macos_service: &'static str,
    roots: &'static [&'static str],
}

const CHROME_SPEC: ChromiumBrowserSpec = ChromiumBrowserSpec {
    label: "chrome",
    secret_service_app: "chrome",
    kwallet_folder: "Chrome Keys",
    kwallet_entry: "Chrome Safe Storage",
    macos_service: "Chrome Safe Storage",
    roots: &[
        ".config/google-chrome",
        ".config/google-chrome-beta",
        ".config/google-chrome-unstable",
        ".var/app/com.google.Chrome/config/google-chrome",
        "Library/Application Support/Google/Chrome",
    ],
};

const BRAVE_SPEC: ChromiumBrowserSpec = ChromiumBrowserSpec {
    label: "brave",
    secret_service_app: "brave",
    kwallet_folder: "Brave Keys",
    kwallet_entry: "Brave Safe Storage",
    macos_service: "Brave Safe Storage",
    roots: &[
        ".config/BraveSoftware/Brave-Browser",
        ".var/app/com.brave.Browser/config/BraveSoftware/Brave-Browser",
        "snap/brave/current/.config/BraveSoftware/Brave-Browser",
        "Library/Application Support/BraveSoftware/Brave-Browser",
    ],
};

const CHROMIUM_SPEC: ChromiumBrowserSpec = ChromiumBrowserSpec {
    label: "chromium",
    secret_service_app: "chromium",
    kwallet_folder: "Chromium Keys",
    kwallet_entry: "Chromium Safe Storage",
    macos_service: "Chromium Safe Storage",
    roots: &[
        ".config/chromium",
        ".var/app/org.chromium.Chromium/config/chromium",
        "snap/chromium/common/chromium",
        "Library/Application Support/Chromium",
    ],
};

const ORCA_SPEC: ChromiumBrowserSpec = ChromiumBrowserSpec {
    label: "orca-browser",
    secret_service_app: "chromium",
    kwallet_folder: "Chromium Keys",
    kwallet_entry: "Chromium Safe Storage",
    macos_service: "Chromium Safe Storage",
    roots: &[".config/orca/Partitions/orca-browser"],
};

pub fn import_from_browser(choice: BrowserChoice) -> Result<Credentials> {
    import_browser_candidates(choice)?
        .into_iter()
        .next()
        .ok_or_else(|| BardError::BrowserImport("no logged-in browser session found".into()))
}

/// Return all candidate browser credential sets in priority order (for auto-fallback validation).
pub fn import_browser_candidates(choice: BrowserChoice) -> Result<Vec<Credentials>> {
    let browsers: Vec<BrowserChoice> = match choice {
        BrowserChoice::Auto => vec![
            BrowserChoice::Firefox,
            BrowserChoice::Chrome,
            BrowserChoice::Brave,
            BrowserChoice::Chromium,
            BrowserChoice::Orca,
        ],
        single => vec![single],
    };

    let mut found = Vec::new();
    let mut errors = Vec::new();

    for browser in browsers {
        match import_specific_all(browser) {
            Ok(mut list) => {
                let before = found.len();
                for creds in list.drain(..) {
                    if creds.has_required() {
                        found.push(creds);
                    }
                }
                if found.len() == before {
                    errors.push(format!("{browser:?}: no __Secure-1PSID cookie found"));
                }
            }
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

fn import_specific_all(browser: BrowserChoice) -> Result<Vec<Credentials>> {
    match browser {
        BrowserChoice::Firefox => import_firefox_all(),
        BrowserChoice::Chrome => import_chromium_browser(&CHROME_SPEC),
        BrowserChoice::Brave => import_chromium_browser(&BRAVE_SPEC),
        BrowserChoice::Chromium => import_chromium_browser(&CHROMIUM_SPEC),
        BrowserChoice::Orca => import_chromium_browser(&ORCA_SPEC),
        BrowserChoice::Auto => unreachable!(),
    }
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

fn import_firefox_all() -> Result<Vec<Credentials>> {
    let home = dirs::home_dir()
        .ok_or_else(|| BardError::BrowserImport("could not determine home directory".into()))?;

    let roots = [
        home.join(".config/mozilla/firefox"),
        home.join(".mozilla/firefox"),
        home.join(".var/app/org.mozilla.firefox/.mozilla/firefox"),
        home.join("snap/firefox/common/.mozilla/firefox"),
        home.join("Library/Application Support/Firefox/Profiles"),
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

    if dbs.is_empty() {
        return Err(BardError::BrowserImport(
            "no Firefox profile directory found".into(),
        ));
    }

    // Prefer most recently modified Firefox profile
    dbs.sort_by(|a, b| b.1.cmp(&a.1));

    let mut out = Vec::new();
    for (db_path, _) in dbs {
        let Ok((_tmp, copy_path)) = copy_sqlite_to_temp(&db_path) else {
            continue;
        };
        let Ok(conn) = Connection::open_with_flags(&copy_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        else {
            continue;
        };
        let Ok(mut stmt) = conn.prepare(
            "SELECT host, name, value FROM moz_cookies WHERE host LIKE '%google.com' ORDER BY lastAccessed ASC",
        ) else {
            continue;
        };

        let Ok(rows) = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        }) else {
            continue;
        };

        let mut cookies = BTreeMap::new();
        for row in rows.flatten() {
            let (host, name, value) = row;
            if value.is_empty() {
                continue;
            }
            if !cookies.contains_key(&name)
                || host == "gemini.google.com"
                || host == ".google.com"
            {
                cookies.insert(name, value);
            }
        }

        if cookies.contains_key("__Secure-1PSID") {
            let profile_name = db_path
                .parent()
                .and_then(|p| p.file_name())
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "default".into());
            out.push(Credentials {
                cookies,
                source: format!("firefox:{profile_name}"),
                updated_at: Utc::now(),
                last_rotated_at: None,
                rotate_interval_secs: None,
            });
        }
    }

    if out.is_empty() {
        return Err(BardError::BrowserImport(
            "no Firefox profile with Google session cookies found".into(),
        ));
    }
    Ok(out)
}

/// Discover all Chromium-family profile cookie databases (`Cookies` or `Network/Cookies`)
/// across all profiles (`Default`, `Profile 1`, `Profile 2`, ...), sorted newest-first.
fn discover_chromium_cookie_dbs(spec: &ChromiumBrowserSpec) -> Result<Vec<(PathBuf, String)>> {
    let home = dirs::home_dir()
        .ok_or_else(|| BardError::BrowserImport("could not determine home directory".into()))?;

    let mut dbs: Vec<(PathBuf, String, std::time::SystemTime)> = Vec::new();

    for rel in spec.roots {
        let root = home.join(rel);
        if !root.is_dir() {
            continue;
        }

        // Case 1: direct Cookies DB inside root (e.g. Orca partition)
        for direct in [root.join("Cookies"), root.join("Network/Cookies")] {
            if direct.is_file() {
                let mtime = direct
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(std::time::UNIX_EPOCH);
                dbs.push((direct, spec.label.to_string(), mtime));
            }
        }

        // Case 2: standard Chromium profile subdirectories (Default, Profile *, etc.)
        if let Ok(entries) = fs::read_dir(&root) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_dir() {
                    continue;
                }
                let profile_name = entry.file_name().to_string_lossy().to_string();
                for candidate in [path.join("Cookies"), path.join("Network/Cookies")] {
                    if candidate.is_file() {
                        let mtime = candidate
                            .metadata()
                            .and_then(|m| m.modified())
                            .unwrap_or(std::time::UNIX_EPOCH);
                        dbs.push((
                            candidate,
                            format!("{}:{profile_name}", spec.label),
                            mtime,
                        ));
                    }
                }
            }
        }
    }

    // Prefer most recently updated profile first
    dbs.sort_by(|a, b| b.2.cmp(&a.2));
    Ok(dbs.into_iter().map(|(p, label, _)| (p, label)).collect())
}

fn import_chromium_browser(spec: &ChromiumBrowserSpec) -> Result<Vec<Credentials>> {
    let dbs = discover_chromium_cookie_dbs(spec)?;
    if dbs.is_empty() {
        return Err(BardError::BrowserImport(format!(
            "{}: cookie database not found",
            spec.label
        )));
    }

    // Lazily fetch the OS keyring password only if we actually encounter encrypted `v11`/`v10` cookies
    let mut keyring_secret: Option<Option<String>> = None;
    let mut out = Vec::new();
    let mut saw_encrypted_without_key = false;

    for (db_path, source_label) in dbs {
        let Ok((_tmp, copy_path)) = copy_sqlite_to_temp(&db_path) else {
            continue;
        };
        let Ok(conn) = Connection::open_with_flags(&copy_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        else {
            continue;
        };
        let Ok(mut stmt) = conn.prepare(
            "SELECT host_key, name, value, encrypted_value FROM cookies WHERE host_key LIKE '%google.com'",
        ) else {
            continue;
        };

        let Ok(rows) = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Vec<u8>>(3)?,
            ))
        }) else {
            continue;
        };

        let mut cookies = BTreeMap::new();
        for row in rows.flatten() {
            let (host, name, value, encrypted) = row;
            let decoded = if !value.is_empty() {
                Some(value)
            } else if !encrypted.is_empty() {
                let prefix = encrypted.get(..3);
                let pw_opt: Option<&str> = if prefix == Some(b"v11")
                    || (cfg!(target_os = "macos") && prefix == Some(b"v10"))
                {
                    if keyring_secret.is_none() {
                        keyring_secret = Some(fetch_os_keyring_password(spec));
                    }
                    keyring_secret.as_ref().and_then(|o| o.as_deref())
                } else {
                    None
                };

                let dec = decrypt_chromium_cookie(&encrypted, &host, pw_opt);
                if dec.is_none() && prefix == Some(b"v11") && pw_opt.is_none() {
                    saw_encrypted_without_key = true;
                }
                dec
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

        if cookies.contains_key("__Secure-1PSID") {
            out.push(Credentials {
                cookies,
                source: source_label,
                updated_at: Utc::now(),
                last_rotated_at: None,
                rotate_interval_secs: None,
            });
        }
    }

    if out.is_empty() {
        if saw_encrypted_without_key {
            return Err(BardError::BrowserImport(format!(
                "{}: cookies are v11-encrypted, but could not retrieve '{}' from GNOME Keyring (secret-tool) or KDE Wallet (kwallet-query)",
                spec.label, spec.kwallet_entry
            )));
        }
        return Err(BardError::BrowserImport(format!(
            "{}: no Google __Secure-1PSID cookie found in any profile",
            spec.label
        )));
    }

    Ok(out)
}

/// Fetch Chromium's OS-stored cookie encryption password from Secret Service, KWallet, or macOS Keychain.
fn fetch_os_keyring_password(spec: &ChromiumBrowserSpec) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        if let Some(pw) = run_capture(
            "security",
            &["find-generic-password", "-w", "-s", spec.macos_service],
        ) {
            return Some(pw);
        }
        return None;
    }

    #[cfg(target_os = "linux")]
    {
        // 1. Freedesktop Secret Service (GNOME Keyring / KDE Secret Service)
        if let Some(pw) = run_capture(
            "secret-tool",
            &[
                "lookup",
                "xdg:schema",
                "chrome_libsecret_os_crypt_password_v2",
                "application",
                spec.secret_service_app,
            ],
        ) {
            return Some(pw);
        }
        if let Some(pw) = run_capture(
            "secret-tool",
            &["lookup", "application", spec.secret_service_app],
        ) {
            return Some(pw);
        }

        // 2. KDE Wallet (`kwallet-query`)
        let mut folders_entries = vec![(spec.kwallet_folder, spec.kwallet_entry)];
        if spec.kwallet_folder != "Chromium Keys" {
            folders_entries.push(("Chromium Keys", "Chromium Safe Storage"));
        }
        for (folder, entry) in folders_entries {
            if let Some(pw) = run_capture(
                "kwallet-query",
                &["-r", entry, "-f", folder, "kdewallet"],
            ) {
                return Some(pw);
            }
        }
        None
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = spec;
        None
    }
}

fn run_capture(bin: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(bin).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let s = String::from_utf8(output.stdout).ok()?;
    let trimmed = s.trim_end_matches(&['\r', '\n'][..]);
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Decrypt a Chromium `v10` or `v11` AES-128-CBC encrypted cookie value.
///
/// - Linux `v10`: password = `"peanuts"`, PBKDF2-HMAC-SHA1(1 iter, salt `"saltysalt"`).
/// - Linux `v11`: password from GNOME Keyring / KDE Wallet, PBKDF2-HMAC-SHA1(1 iter, salt `"saltysalt"`).
/// - macOS `v10`: password from macOS Keychain, PBKDF2-HMAC-SHA1(1003 iters, salt `"saltysalt"`).
/// - Chromium >= 130 prepends `SHA256(host_key)` (32 bytes) to the plaintext before encryption.
pub(crate) fn decrypt_chromium_cookie(
    encrypted: &[u8],
    host_key: &str,
    keyring_password: Option<&str>,
) -> Option<String> {
    if encrypted.len() <= 3 {
        return None;
    }
    let prefix = &encrypted[..3];
    let (password, iterations): (&str, u32) = match prefix {
        b"v11" => (keyring_password?, 1),
        b"v10" => {
            if cfg!(target_os = "macos") {
                (keyring_password.unwrap_or("peanuts"), 1003)
            } else {
                ("peanuts", 1)
            }
        }
        _ => return None,
    };

    decrypt_aes128_cbc_cookie(&encrypted[3..], host_key, password, iterations)
}

pub(crate) fn decrypt_aes128_cbc_cookie(
    ciphertext: &[u8],
    host_key: &str,
    password: &str,
    iterations: u32,
) -> Option<String> {
    let mut key = [0u8; 16];
    pbkdf2_hmac::<Sha1>(password.as_bytes(), b"saltysalt", iterations, &mut key);
    let iv = [b' '; 16];
    let mut buf = ciphertext.to_vec();
    let pt = Aes128CbcDec::new(&key.into(), &iv.into())
        .decrypt_padded_mut::<Pkcs7>(&mut buf)
        .ok()?;

    // Chromium >= 130 prepends SHA256(host_key) (32 bytes) to the cookie value
    let host_hash = Sha256::digest(host_key.as_bytes());
    if pt.len() >= 32 && pt[..32] == host_hash[..] {
        let val = std::str::from_utf8(&pt[32..]).ok()?;
        if val.chars().all(|c| !c.is_control()) {
            return Some(val.to_string());
        }
    }

    // Older Chromium without host hash prefix
    if let Ok(s) = std::str::from_utf8(pt) {
        if s.chars().all(|c| !c.is_control()) {
            return Some(s.to_string());
        }
    }

    // Fallback if domain hash differs slightly (e.g. leading dot normalization)
    if pt.len() > 32 {
        if let Ok(s) = std::str::from_utf8(&pt[32..]) {
            if s.chars().all(|c| !c.is_control()) {
                return Some(s.to_string());
            }
        }
    }

    None
}
