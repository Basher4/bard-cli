use crate::auth::Credentials;
use crate::error::{BardError, Result};
use crate::protocol::{
    base_headers, next_reqid, parse_wrb_line, send_with_retry, SessionTokens, STREAM_GENERATE_URL,
};
use crate::types::{
    ConversationContext, GeneratedImage, StreamEvent, TurnResult, UploadedFile, WebSource,
};
use futures_util::{Stream, StreamExt};
use reqwest::header::{HeaderValue, CONTENT_TYPE};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::pin::Pin;

pub type EventStream = Pin<Box<dyn Stream<Item = Result<StreamEvent>> + Send>>;

pub struct StreamParams {
    pub prompt: String,
    pub model_id: Option<String>,
    pub model_label: Option<String>,
    pub context: ConversationContext,
    pub uploaded_files: Vec<UploadedFile>,
    pub gem_id: Option<String>,
    pub locale: String,
}

pub async fn stream_generate(
    http: reqwest::Client,
    creds: Credentials,
    tokens: SessionTokens,
    params: StreamParams,
) -> Result<EventStream> {
    let url = reqwest::Url::parse_with_params(
        STREAM_GENERATE_URL,
        &[
            ("bl", tokens.bl.as_str()),
            ("f.sid", tokens.fsid.as_str()),
            ("hl", params.locale.as_str()),
            ("_reqid", &next_reqid().to_string()),
            ("rt", "c"),
        ],
    )
    .map_err(|e| BardError::Protocol(format!("invalid StreamGenerate url: {e}")))?;

    let prompt_arr = if params.uploaded_files.is_empty() {
        json!([params.prompt])
    } else {
        let files_json: Vec<Value> = params
            .uploaded_files
            .iter()
            .map(|f| json!([[f.remote_path, 1, null, f.mime_type], f.file_name]))
            .collect();
        json!([params.prompt, 0, null, files_json])
    };

    let ctx_arr = json!([params.context.cid, params.context.rid, params.context.rcid]);

    let mut inner_vec: Vec<Value> = vec![prompt_arr, json!([params.locale]), ctx_arr];
    if let Some(ref gem_id) = params.gem_id {
        // Gem ID sits at index 19 of the inner request array.
        while inner_vec.len() < 19 {
            inner_vec.push(Value::Null);
        }
        inner_vec.push(Value::String(gem_id.clone()));
    }

    let inner_str = serde_json::to_string(&Value::Array(inner_vec))?;
    let f_req = serde_json::to_string(&json!([null, inner_str]))?;

    let mut headers = base_headers(&creds)?;
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/x-www-form-urlencoded;charset=utf-8"),
    );
    headers.insert(
        reqwest::header::ACCEPT_ENCODING,
        HeaderValue::from_static("identity"),
    );
    headers.insert("x-same-domain", HeaderValue::from_static("1"));

    if let Some(ref model_id) = params.model_id {
        let hdr_val = serde_json::to_string(&json!([1, null, null, null, model_id]))?;
        headers.insert(
            "x-goog-ext-525001261-jspb",
            HeaderValue::from_str(&hdr_val)
                .map_err(|e| BardError::Protocol(format!("invalid model header: {e}")))?,
        );
    }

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
    if !status.is_success() {
        let err_body = resp.text().await.unwrap_or_default();
        return Err(BardError::Protocol(format!(
            "StreamGenerate failed (HTTP {status}): {}",
            &err_body[..err_body.len().min(300)]
        )));
    }

    let byte_stream = resp.bytes_stream();
    let model_label = params.model_label;

    let stream = futures_util::stream::unfold(
        StreamState {
            byte_stream: Box::pin(byte_stream),
            buf: Vec::new(),
            pending_events: std::collections::VecDeque::new(),
            emitted_meta: false,
            prev_text: String::new(),
            prev_thoughts: String::new(),
            context: ConversationContext::default(),
            title: None,
            sources: Vec::new(),
            images: Vec::new(),
            model_label,
            finished: false,
            saw_payload: false,
        },
        |mut state| async move {
            loop {
                if let Some(ev) = state.pending_events.pop_front() {
                    return Some((Ok(ev), state));
                }
                if state.finished {
                    return None;
                }

                match state.byte_stream.next().await {
                    Some(Ok(chunk)) => {
                        state.buf.extend_from_slice(&chunk);
                        state.drain_complete_lines();
                    }
                    Some(Err(e)) => {
                        state.finished = true;
                        return Some((Err(BardError::Http(e)), state));
                    }
                    None => {
                        state.flush_remaining();
                        state.finished = true;
                        if !state.saw_payload && state.prev_text.is_empty() {
                            return Some((
                                Err(BardError::Protocol(
                                    "empty response from Gemini (session may have expired; try `bard-cli auth login`)"
                                        .into(),
                                )),
                                state,
                            ));
                        }
                        let done = TurnResult {
                            context: state.context.clone(),
                            text: state.prev_text.clone(),
                            thoughts: if state.prev_thoughts.is_empty() {
                                None
                            } else {
                                Some(state.prev_thoughts.clone())
                            },
                            sources: state.sources.clone(),
                            images: state.images.clone(),
                            title: state.title.clone(),
                            model_label: state.model_label.clone(),
                        };
                        state.pending_events.push_back(StreamEvent::Done(done));
                    }
                }
            }
        },
    );

    Ok(Box::pin(stream))
}

struct StreamState {
    byte_stream: Pin<Box<dyn Stream<Item = std::result::Result<bytes::Bytes, reqwest::Error>> + Send>>,
    buf: Vec<u8>,
    pending_events: std::collections::VecDeque<StreamEvent>,
    emitted_meta: bool,
    prev_text: String,
    prev_thoughts: String,
    context: ConversationContext,
    title: Option<String>,
    sources: Vec<WebSource>,
    images: Vec<GeneratedImage>,
    model_label: Option<String>,
    finished: bool,
    saw_payload: bool,
}

impl StreamState {
    fn drain_complete_lines(&mut self) {
        while let Some(pos) = self.buf.iter().position(|&b| b == b'\n') {
            let line_bytes: Vec<u8> = self.buf.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&line_bytes);
            self.process_line(&line);
        }
    }

    fn flush_remaining(&mut self) {
        if !self.buf.is_empty() {
            let line = String::from_utf8_lossy(&self.buf).into_owned();
            self.buf.clear();
            self.process_line(&line);
        }
    }

    fn process_line(&mut self, line: &str) {
        let mut frames = Vec::new();
        parse_wrb_line(line, &mut frames);
        for (_, payload) in frames {
            self.process_payload(&payload);
        }
    }

    fn process_payload(&mut self, payload: &Value) {
        self.saw_payload = true;

        // Conversation metadata: payload[1] = [cid, rid, ...]
        if let Some(meta) = payload.get(1).and_then(|v| v.as_array()) {
            if let Some(cid) = meta.first().and_then(|v| v.as_str()) {
                if !cid.is_empty() {
                    self.context.cid = cid.to_string();
                }
            }
            if let Some(rid) = meta.get(1).and_then(|v| v.as_str()) {
                if !rid.is_empty() {
                    self.context.rid = rid.to_string();
                }
            }
        }

        // Conversation auto-generated title: payload[2][0][0]
        if let Some(t) = payload
            .get(2)
            .and_then(|v| v.get(0))
            .and_then(|v| v.get(0))
            .and_then(|v| v.as_str())
        {
            if !t.is_empty() {
                self.title = Some(t.to_string());
            }
        }

        // Candidates: payload[4][0]
        let Some(cand) = payload
            .get(4)
            .and_then(|v| v.as_array())
            .and_then(|a| a.first())
        else {
            return;
        };

        if let Some(rcid) = cand.get(0).and_then(|v| v.as_str()) {
            if !rcid.is_empty() {
                self.context.rcid = rcid.to_string();
            }
        }

        if !self.emitted_meta && !self.context.cid.is_empty() && !self.context.rcid.is_empty() {
            self.emitted_meta = true;
            self.pending_events.push_back(StreamEvent::Metadata {
                cid: self.context.cid.clone(),
                rid: self.context.rid.clone(),
                rcid: self.context.rcid.clone(),
            });
        }

        // Thoughts: cand[37][0][0]
        if let Some(full_thoughts) = cand
            .get(37)
            .and_then(|v| v.get(0))
            .and_then(|v| v.get(0))
            .and_then(|v| v.as_str())
        {
            if full_thoughts.len() > self.prev_thoughts.len() {
                let delta = if let Some(suffix) = full_thoughts.strip_prefix(&self.prev_thoughts) {
                    suffix.to_string()
                } else {
                    full_thoughts.to_string()
                };
                if !delta.is_empty() {
                    self.pending_events.push_back(StreamEvent::ThoughtDelta { delta });
                }
                self.prev_thoughts = full_thoughts.to_string();
            }
        }

        // Text: cand[1][0]
        if let Some(full_text) = cand
            .get(1)
            .and_then(|v| v.get(0))
            .and_then(|v| v.as_str())
        {
            // Ignore Gemini's placeholder card URL if it appears transiently before real text
            if !full_text.starts_with("http://googleusercontent.com/card_content/") {
                if full_text.len() > self.prev_text.len() {
                    let delta = if let Some(suffix) = full_text.strip_prefix(&self.prev_text) {
                        suffix.to_string()
                    } else {
                        // Occasionally Gemini revises formatting mid-stream; emit only non-overlapping tail
                        let common = common_prefix_len(&self.prev_text, full_text);
                        full_text[common..].to_string()
                    };
                    if !delta.is_empty() {
                        self.pending_events.push_back(StreamEvent::TextDelta { delta });
                    }
                    self.prev_text = full_text.to_string();
                } else if !full_text.is_empty() && self.prev_text.is_empty() {
                    self.pending_events.push_back(StreamEvent::TextDelta {
                        delta: full_text.to_string(),
                    });
                    self.prev_text = full_text.to_string();
                }
            }
        }

        // Generated images: cand[12][7][0] -> [[ [url], ... , title ], ...]
        let images = extract_images(cand);
        if !images.is_empty() {
            self.images = images;
        }

        // Web citations / grounding sources
        let sources = extract_sources(cand);
        if !sources.is_empty() {
            self.sources = sources;
        }
    }
}

fn common_prefix_len(a: &str, b: &str) -> usize {
    a.char_indices()
        .zip(b.chars())
        .take_while(|((_, ca), cb)| ca == cb)
        .map(|((idx, ch), _)| idx + ch.len_utf8())
        .last()
        .unwrap_or(0)
}

fn extract_images(cand: &Value) -> Vec<GeneratedImage> {
    let mut out = Vec::new();
    // Generated images at cand[12][7][0]
    if let Some(arr) = cand
        .get(12)
        .and_then(|v| v.get(7))
        .and_then(|v| v.get(0))
        .and_then(|v| v.as_array())
    {
        for img in arr {
            let url = img
                .get(0)
                .and_then(|v| v.get(3))
                .and_then(|v| v.get(3))
                .and_then(|v| v.as_str())
                .or_else(|| {
                    img.get(0)
                        .and_then(|v| v.get(0))
                        .and_then(|v| v.as_str())
                });
            if let Some(u) = url {
                if u.starts_with("http") {
                    let title = img
                        .get(3)
                        .and_then(|v| v.get(6))
                        .and_then(|v| v.as_str())
                        .unwrap_or("Generated image")
                        .to_string();
                    let alt = img
                        .get(3)
                        .and_then(|v| v.get(5))
                        .and_then(|v| v.get(0))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    out.push(GeneratedImage {
                        url: u.to_string(),
                        title,
                        alt,
                    });
                }
            }
        }
    }
    // Web images at cand[12][1]
    if let Some(arr) = cand
        .get(12)
        .and_then(|v| v.get(1))
        .and_then(|v| v.as_array())
    {
        for img in arr {
            if let Some(u) = img
                .get(0)
                .and_then(|v| v.get(0))
                .and_then(|v| v.get(0))
                .and_then(|v| v.as_str())
            {
                if u.starts_with("http") {
                    let title = img
                        .get(7)
                        .and_then(|v| v.get(0))
                        .and_then(|v| v.as_str())
                        .unwrap_or("Image")
                        .to_string();
                    out.push(GeneratedImage {
                        url: u.to_string(),
                        title,
                        alt: String::new(),
                    });
                }
            }
        }
    }
    out
}

/// Extract grounded web citation sources recursively from candidate citation arrays.
fn extract_sources(cand: &Value) -> Vec<WebSource> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    // Look inside known citation/grounding slots: cand[4], cand[12][0], cand[31]
    for slot in [
        cand.get(4),
        cand.get(12).and_then(|v| v.get(0)),
        cand.get(31),
    ] {
        if let Some(v) = slot {
            collect_urls(v, &mut seen, &mut out);
        }
    }
    out
}

fn collect_urls(val: &Value, seen: &mut HashSet<String>, out: &mut Vec<WebSource>) {
    match val {
        Value::Array(arr) => {
            // Common Gemini source shape: ["https://...", "Title", ...] or [..., "https://...", ...]
            let mut found_url: Option<&str> = None;
            let mut found_title: Option<&str> = None;
            for item in arr {
                if let Some(s) = item.as_str() {
                    if (s.starts_with("https://") || s.starts_with("http://"))
                        && !s.contains("googleusercontent.com")
                        && !s.contains("gstatic.com")
                        && !s.contains("google.com/maps/vt")
                    {
                        found_url = Some(s);
                    } else if found_title.is_none()
                        && s.len() >= 3
                        && s.len() <= 160
                        && !s.starts_with("rc_")
                        && !s.starts_with("c_")
                    {
                        found_title = Some(s);
                    }
                }
            }
            if let Some(u) = found_url {
                if seen.insert(u.to_string()) {
                    let title = found_title
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| {
                            url::Url::parse(u)
                                .ok()
                                .and_then(|p| p.host_str().map(|h| h.to_string()))
                                .unwrap_or_else(|| u.to_string())
                        });
                    out.push(WebSource {
                        title,
                        url: u.to_string(),
                    });
                }
            }
            for item in arr {
                collect_urls(item, seen, out);
            }
        }
        Value::Object(map) => {
            for v in map.values() {
                collect_urls(v, seen, out);
            }
        }
        _ => {}
    }
}
