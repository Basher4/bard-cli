use crate::error::{BardError, Result};
use crate::protocol::{DEFAULT_UA, UPLOAD_URL};
use crate::types::UploadedFile;
use reqwest::header::{HeaderMap, HeaderValue, USER_AGENT};
use reqwest::multipart::{Form, Part};
use std::path::Path;

/// Upload a local file to Gemini's `content-push.googleapis.com/upload` service.
pub async fn upload_file(http: &reqwest::Client, path: &Path) -> Result<UploadedFile> {
    if !path.is_file() {
        return Err(BardError::Upload(format!(
            "file does not exist or is not a regular file: {}",
            path.display()
        )));
    }

    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "attachment".to_string());

    let mime_type = mime_guess::from_path(path)
        .first_or_octet_stream()
        .essence_str()
        .to_string();

    let data = tokio::fs::read(path).await?;
    let part = Part::bytes(data)
        .file_name(file_name.clone())
        .mime_str(&mime_type)
        .map_err(|e| BardError::Upload(format!("invalid mime type {mime_type}: {e}")))?;

    let form = Form::new().part("file", part);

    let mut headers = HeaderMap::new();
    headers.insert("Push-ID", HeaderValue::from_static("feeds/mcudyrk2a4khkz"));
    headers.insert(USER_AGENT, HeaderValue::from_static(DEFAULT_UA));

    let resp = http
        .post(UPLOAD_URL)
        .headers(headers)
        .multipart(form)
        .send()
        .await?;

    let status = resp.status();
    let body = resp.text().await?.trim().to_string();
    if !status.is_success() || !body.starts_with('/') {
        return Err(BardError::Upload(format!(
            "upload of '{}' failed (HTTP {status}): {body}",
            path.display()
        )));
    }

    Ok(UploadedFile {
        remote_path: body,
        file_name,
        mime_type,
    })
}
