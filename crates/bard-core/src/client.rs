use crate::auth::browser::import_browser_candidates;
use crate::auth::{BrowserChoice, Credentials};
use crate::config::AppConfig;
use crate::error::{BardError, Result};
use crate::protocol::stream::{stream_generate, EventStream, StreamParams};
use crate::protocol::upload::upload_file;
use crate::protocol::{
    base_headers, batchexecute, bootstrap_session, build_http_client, rotate_cookies,
    RotateOutcome, SessionTokens,
};
use crate::types::{
    AccountInfo, ConversationDetail, ConversationListPage, ConversationSummary, ConversationTurn,
    Gem, MemoryItem, ModelCatalog, ModelInfo, SearchHit, SendRequest, StorageQuota, ThinkingLevel,
    ThinkingVariant,
};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::{Arc, RwLock};

#[derive(Clone)]
pub struct GeminiClient {
    http: reqwest::Client,
    creds: Arc<RwLock<Credentials>>,
    tokens: Arc<RwLock<SessionTokens>>,
    locale: String,
    cached_models: Option<ModelCatalog>,
}

impl GeminiClient {
    /// Connect to Gemini Web, automatically rotating stale `__Secure-1PSIDTS`
    /// cookies via `accounts.google.com/RotateCookies` and falling back to
    /// re-importing from the browser if the stored session expired.
    pub async fn connect(creds: Credentials, cfg: &AppConfig) -> Result<Self> {
        Self::connect_with_progress(creds, cfg, |_| {}).await
    }

    /// Same as `connect`, but invokes `on_status` with human-readable stages
    /// (e.g. `"Refreshing session cookies…"`, `"Connecting to gemini.google.com…"`).
    pub async fn connect_with_progress<F>(
        mut creds: Credentials,
        cfg: &AppConfig,
        mut on_status: F,
    ) -> Result<Self>
    where
        F: FnMut(&str),
    {
        let http = build_http_client(cfg.timeout_secs)?;
        let mut rotated_already = false;

        // 1. Proactively rotate short-lived __Secure-1PSIDTS if stale (>= ~9 min)
        if !creds.source.starts_with("env:") && creds.needs_rotation() {
            on_status("Refreshing session cookies…");
            let _ = rotate_cookies(&http, &mut creds).await;
            rotated_already = true;
        }

        // 2. Bootstrap /app session tokens
        on_status("Connecting to gemini.google.com…");
        let tokens = match bootstrap_session(&http, &mut creds).await {
            Ok(t) => t,
            Err(BardError::SessionExpired) => {
                // 2a. Try RotateCookies once if we haven't already
                let mut recovered = None;
                if !rotated_already {
                    on_status("Rotating expired session cookies…");
                    if rotate_cookies(&http, &mut creds).await.is_ok() {
                        on_status("Reconnecting to gemini.google.com…");
                        if let Ok(t) = bootstrap_session(&http, &mut creds).await {
                            recovered = Some(t);
                        }
                    }
                }

                // 2b. Silently re-import fresh cookies from the user's browser if stored source was a browser
                if recovered.is_none()
                    && !creds.source.starts_with("env:")
                    && !creds.source.starts_with("manual:")
                {
                    on_status("Re-importing fresh cookies from browser…");
                    let preferred = creds.browser_source().unwrap_or(BrowserChoice::Auto);
                    let mut candidates = import_browser_candidates(preferred).unwrap_or_default();
                    if candidates.is_empty() && preferred != BrowserChoice::Auto {
                        candidates =
                            import_browser_candidates(BrowserChoice::Auto).unwrap_or_default();
                    }
                    for mut cand in candidates {
                        if let Ok(t) = bootstrap_session(&http, &mut cand).await {
                            let _ = cand.save();
                            creds = cand;
                            recovered = Some(t);
                            break;
                        }
                    }
                }

                recovered.ok_or(BardError::SessionExpired)?
            }
            Err(e) => return Err(e),
        };

        Ok(Self {
            http,
            creds: Arc::new(RwLock::new(creds)),
            tokens: Arc::new(RwLock::new(tokens)),
            locale: cfg.locale.clone(),
            cached_models: None,
        })
    }

    /// Connect directly using the supplied credentials without falling back to browser re-import
    /// (used by `auth login` when probing candidate browser profiles).
    pub async fn connect_exact(mut creds: Credentials, cfg: &AppConfig) -> Result<Self> {
        let http = build_http_client(cfg.timeout_secs)?;
        let tokens = bootstrap_session(&http, &mut creds).await?;
        Ok(Self {
            http,
            creds: Arc::new(RwLock::new(creds)),
            tokens: Arc::new(RwLock::new(tokens)),
            locale: cfg.locale.clone(),
            cached_models: None,
        })
    }

    pub fn tokens(&self) -> SessionTokens {
        self.tokens.read().unwrap().clone()
    }

    pub fn credentials(&self) -> Credentials {
        self.creds.read().unwrap().clone()
    }

    pub fn rotation_interval_secs(&self) -> u64 {
        self.creds.read().unwrap().rotation_interval_secs()
    }

    /// Proactively rotate `__Secure-1PSIDTS` / `SIDCC` cookies via `accounts.google.com/RotateCookies`
    /// and update the shared credential store for all cloned `GeminiClient` handles.
    pub async fn refresh_cookies(&self) -> Result<RotateOutcome> {
        let mut creds = self.credentials();
        let outcome = rotate_cookies(&self.http, &mut creds).await?;
        *self.creds.write().unwrap() = creds;
        Ok(outcome)
    }

    /// Refresh both cookies (via `RotateCookies`) and `/app` session tokens (`SNlM0e`, `cfb2h`, `FdrFJe`).
    pub async fn refresh_session(&self) -> Result<RotateOutcome> {
        let mut creds = self.credentials();
        let outcome = rotate_cookies(&self.http, &mut creds).await?;
        if let Ok(new_tokens) = bootstrap_session(&self.http, &mut creds).await {
            *self.tokens.write().unwrap() = new_tokens;
        }
        *self.creds.write().unwrap() = creds;
        Ok(outcome)
    }

    async fn call_rpc(&self, rpcid: &str, payload_json: &str) -> Result<Vec<Value>> {
        let creds = self.credentials();
        let tokens = self.tokens();
        match batchexecute(&self.http, &creds, &tokens, &self.locale, rpcid, payload_json).await {
            Ok(frames) => Ok(frames),
            Err(BardError::SessionExpired) => {
                // Attempt one transparent cookie + token refresh and retry
                let _ = self.refresh_session().await;
                let creds2 = self.credentials();
                let tokens2 = self.tokens();
                batchexecute(
                    &self.http,
                    &creds2,
                    &tokens2,
                    &self.locale,
                    rpcid,
                    payload_json,
                )
                .await
            }
            Err(e) => Err(e),
        }
    }

    pub async fn account_info(&self) -> Result<AccountInfo> {
        let storage = self.get_storage_quota().await.ok().flatten();
        let tokens = self.tokens();
        let creds = self.credentials();
        Ok(AccountInfo {
            email: tokens.email,
            user_id: tokens.user_id,
            build_label: tokens.bl,
            cookie_source: creds.source,
            cookie_count: creds.cookies.len(),
            storage,
        })
    }

    pub async fn get_storage_quota(&self) -> Result<Option<StorageQuota>> {
        let frames = self.call_rpc("yrsZZd", "[]").await?;
        let Some(first) = frames.first() else {
            return Ok(None);
        };
        if let Some(arr) = first.get(0).and_then(|v| v.as_array()) {
            let used = arr.get(1).and_then(|v| v.as_u64());
            let total = arr.get(2).and_then(|v| v.as_u64());
            if let (Some(used_bytes), Some(total_bytes)) = (used, total) {
                return Ok(Some(StorageQuota {
                    used_bytes,
                    total_bytes,
                }));
            }
        }
        Ok(None)
    }

    /// Dynamically query `otAQ7b` (`GetUserStatus`) for the models available on this account.
    pub async fn list_models(&mut self) -> Result<ModelCatalog> {
        if let Some(ref cat) = self.cached_models {
            return Ok(cat.clone());
        }

        let frames = self.call_rpc("otAQ7b", "[]").await?;

        let mut models = Vec::new();
        if let Some(root) = frames.first() {
            // Check which models have thinking levels in root[24][1]
            let thinking_labels = parse_thinking_support(root);

            if let Some(raw_models) = root.get(15).and_then(|v| v.as_array()) {
                for m in raw_models {
                    let Some(id) = m.get(0).and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let name = m
                        .get(1)
                        .and_then(|v| v.as_str())
                        .unwrap_or(id)
                        .to_string();
                    let raw_m2 = m.get(2).and_then(|v| v.as_str()).unwrap_or("");
                    let raw_m11 = m.get(11).and_then(|v| v.as_str()).unwrap_or("");
                    let raw_m12 = m.get(12).and_then(|v| v.as_str()).unwrap_or("");
                    let (label, description) = if name.eq_ignore_ascii_case("auto") {
                        let desc = if !raw_m2.is_empty() {
                            raw_m2
                        } else if !raw_m12.is_empty() {
                            raw_m12
                        } else {
                            raw_m11
                        };
                        (name.clone(), desc.to_string())
                    } else {
                        let lbl = if !raw_m2.is_empty() { raw_m2 } else { &name };
                        let desc = if !raw_m11.is_empty() { raw_m11 } else { raw_m12 };
                        (lbl.to_string(), desc.to_string())
                    };
                    let is_default = m.get(7).and_then(|v| v.as_bool()).unwrap_or(false);

                    let thinking_variants =
                        resolve_thinking_variants(id, &name, &label, m, &thinking_labels);

                    models.push(ModelInfo {
                        id: id.to_string(),
                        name,
                        label,
                        description,
                        is_default,
                        thinking_variants,
                    });
                }
            }
        }

        let catalog = ModelCatalog { models };
        self.cached_models = Some(catalog.clone());
        Ok(catalog)
    }

    pub async fn resolve_model(
        &mut self,
        query: Option<&str>,
        thinking: Option<ThinkingLevel>,
    ) -> Result<(Option<String>, Option<String>)> {
        if query.is_none() && thinking.is_none() {
            return Ok((None, None));
        }
        let catalog = self.list_models().await?;
        match catalog.resolve(query, thinking) {
            Some((id, label)) => Ok((Some(id), Some(label))),
            None => Err(BardError::ModelNotFound(
                query.unwrap_or("default").to_string(),
            )),
        }
    }

    /// Upload attachments (if any) and open a streaming Gemini generation request.
    pub async fn send_message(
        &mut self,
        req: SendRequest,
        model_label: Option<String>,
    ) -> Result<EventStream> {
        let mut uploaded = Vec::with_capacity(req.files.len());
        for path in &req.files {
            uploaded.push(upload_file(&self.http, path).await?);
        }

        // Proactively rotate cookies before streaming if due so __Secure-1PSIDTS never goes stale mid-session
        if !self.credentials().source.starts_with("env:") && self.credentials().needs_rotation() {
            let _ = self.refresh_cookies().await;
        }

        stream_generate(
            self.http.clone(),
            self.credentials(),
            self.tokens(),
            StreamParams {
                prompt: req.prompt,
                model_id: req.model_id,
                model_label,
                context: req.context,
                uploaded_files: uploaded,
                gem_id: req.gem_id,
                locale: self.locale.clone(),
            },
        )
        .await
    }

    /// List recent conversations via `MaZiqc` (`ListConversations`).
    pub async fn list_conversations(
        &self,
        limit: usize,
        page_token: Option<&str>,
    ) -> Result<ConversationListPage> {
        let payload = serde_json::to_string(&json!([limit, page_token, [0, null, 1]]))?;
        let frames = self.call_rpc("MaZiqc", &payload).await?;

        let mut items = Vec::new();
        let mut next_page_token = None;

        if let Some(root) = frames.first() {
            next_page_token = root
                .get(1)
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string());

            if let Some(raw_list) = root.get(2).and_then(|v| v.as_array()) {
                for row in raw_list {
                    let Some(id) = row.get(0).and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let title = row
                        .get(1)
                        .and_then(|v| v.as_str())
                        .unwrap_or("(untitled)")
                        .to_string();
                    let updated_at = row
                        .get(5)
                        .and_then(|v| v.get(0))
                        .and_then(|v| v.as_i64());
                    let pinned = row.get(2).and_then(|v| v.as_bool()).unwrap_or(false);
                    let last_rcid = row
                        .get(21)
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string());

                    items.push(ConversationSummary {
                        id: id.to_string(),
                        title,
                        updated_at,
                        last_rcid,
                        pinned,
                    });
                }
            }
        }

        Ok(ConversationListPage {
            items,
            next_page_token,
        })
    }

    /// Server-side full-text conversation search via `qNCTkf` (`SearchConversations`).
    pub async fn search_conversations(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
        let payload = serde_json::to_string(&json!([query, limit]))?;
        let frames = self.call_rpc("qNCTkf", &payload).await?;

        let mut hits = Vec::new();
        if let Some(arr) = frames
            .first()
            .and_then(|v| v.get(0))
            .and_then(|v| v.as_array())
        {
            for item in arr {
                let Some(meta) = item.get(0).and_then(|v| v.as_array()) else {
                    continue;
                };
                let Some(cid) = meta.get(0).and_then(|v| v.as_str()) else {
                    continue;
                };
                let title = meta
                    .get(1)
                    .and_then(|v| v.as_str())
                    .unwrap_or("(untitled)")
                    .to_string();
                let updated_at = meta
                    .get(5)
                    .and_then(|v| v.get(0))
                    .and_then(|v| v.as_i64());
                let snippet = item
                    .get(2)
                    .and_then(|v| v.get(0))
                    .and_then(|v| v.get(1))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                hits.push(SearchHit {
                    conversation_id: cid.to_string(),
                    title,
                    snippet,
                    updated_at,
                });
            }
        }
        Ok(hits)
    }

    /// Fetch conversation turns via `hNvQHb` (`ListConversationTurns`).
    pub async fn get_conversation(&self, cid: &str, limit: usize) -> Result<ConversationDetail> {
        let cid_norm = normalize_cid(cid);
        let payload = serde_json::to_string(&json!([cid_norm, limit, null, 1, [0], [4], null, 1]))?;
        let frames = self.call_rpc("hNvQHb", &payload).await?;

        let mut turns = Vec::new();
        if let Some(raw_turns) = frames
            .first()
            .and_then(|v| v.get(0))
            .and_then(|v| v.as_array())
        {
            // Gemini returns newest-first; reverse to chronological order.
            for t in raw_turns.iter().rev() {
                let rid = t
                    .get(0)
                    .and_then(|v| v.get(1))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let user_prompt = t
                    .get(2)
                    .and_then(|v| v.get(0))
                    .and_then(|v| v.get(0))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let model_id = t
                    .get(2)
                    .and_then(|v| v.get(4))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());

                let cand = t
                    .get(3)
                    .and_then(|v| v.get(0))
                    .and_then(|v| v.get(0));
                let rcid = cand
                    .and_then(|c| c.get(0))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let assistant_text = cand
                    .and_then(|c| c.get(1))
                    .and_then(|v| v.get(0))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let thoughts = cand
                    .and_then(|c| c.get(37))
                    .and_then(|v| v.get(0))
                    .and_then(|v| v.get(0))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());

                turns.push(ConversationTurn {
                    rid,
                    rcid,
                    user_prompt,
                    assistant_text,
                    thoughts,
                    model_id,
                });
            }
        }

        // Try to look up title from recent conversations list (best effort).
        let title = self
            .list_conversations(30, None)
            .await
            .ok()
            .and_then(|p| p.items.into_iter().find(|c| c.id == cid_norm))
            .map(|c| c.title);

        Ok(ConversationDetail {
            id: cid_norm,
            title,
            turns,
        })
    }

    /// Rename a conversation via `MUAZcd` (`UpdateConversation`).
    pub async fn rename_conversation(&self, cid: &str, new_title: &str) -> Result<()> {
        let cid_norm = normalize_cid(cid);
        let payload = serde_json::to_string(&json!([null, [["title"]], [cid_norm, new_title]]))?;
        self.call_rpc("MUAZcd", &payload).await?;
        Ok(())
    }

    /// Pin or unpin a conversation via `YRqng` (`BatchPinConversations`).
    pub async fn pin_conversation(&self, cid: &str, pinned: bool) -> Result<()> {
        let cid_norm = normalize_cid(cid);
        let payload = serde_json::to_string(&json!([[cid_norm], pinned]))?;
        self.call_rpc("YRqng", &payload).await?;
        Ok(())
    }

    /// Delete a conversation via `GzXR5e` (`DeleteConversation`).
    pub async fn delete_conversation(&self, cid: &str) -> Result<()> {
        let cid_norm = normalize_cid(cid);
        let payload = serde_json::to_string(&json!([cid_norm]))?;
        self.call_rpc("GzXR5e", &payload).await?;
        Ok(())
    }

    /// List custom (`kind=2`) and system (`kind=3`) Gems via `CNgdBe` (`ListBots`).
    pub async fn list_gems(&self) -> Result<Vec<Gem>> {
        let mut out = Vec::new();
        for (kind, is_custom) in [(2, true), (3, false)] {
            let payload = serde_json::to_string(&json!([kind, [self.locale], 0]))?;
            let frames = self.call_rpc("CNgdBe", &payload).await?;
            if let Some(arr) = frames
                .first()
                .and_then(|v| v.get(2))
                .and_then(|v| v.as_array())
            {
                for item in arr {
                    let Some(id) = item.get(0).and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let meta = item.get(1);
                    let name = meta
                        .and_then(|m| m.get(0))
                        .and_then(|v| v.as_str())
                        .unwrap_or(id)
                        .to_string();
                    let description = meta
                        .and_then(|m| m.get(1))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    out.push(Gem {
                        id: id.to_string(),
                        name,
                        description,
                        is_custom,
                    });
                }
            }
        }
        Ok(out)
    }

    pub async fn resolve_gem(&self, query: &str) -> Result<Gem> {
        let q = query.trim().to_ascii_lowercase();
        let gems = self.list_gems().await?;
        gems.iter()
            .find(|g| g.id.eq_ignore_ascii_case(&q) || g.name.to_ascii_lowercase() == q)
            .or_else(|| {
                gems.iter()
                    .find(|g| g.name.to_ascii_lowercase().contains(&q))
            })
            .cloned()
            .ok_or_else(|| BardError::GemNotFound(query.to_string()))
    }

    /// List Saved Info / Memories via `ZKcapf` (`ListMemories`).
    pub async fn list_memories(&self) -> Result<Vec<MemoryItem>> {
        let frames = self.call_rpc("ZKcapf", "[]").await?;
        let mut out = Vec::new();
        if let Some(arr) = frames
            .first()
            .and_then(|v| v.get(0))
            .and_then(|v| v.as_array())
        {
            for item in arr {
                let id = item
                    .get(0)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let content = item
                    .get(1)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                if !id.is_empty() || !content.is_empty() {
                    out.push(MemoryItem { id, content });
                }
            }
        }
        Ok(out)
    }

    /// Create a Saved Info / Memory item via `xVRQX` (`CreateMemory`).
    pub async fn create_memory(&self, content: &str) -> Result<Option<String>> {
        let payload = serde_json::to_string(&json!([[null, content]]))?;
        let frames = self.call_rpc("xVRQX", &payload).await?;
        let id = frames
            .first()
            .and_then(|v| v.get(0))
            .and_then(|v| v.get(0))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());
        Ok(id)
    }

    /// Delete a Saved Info / Memory item via `Ok9j9b` (`DeleteMemory`).
    pub async fn delete_memory(&self, id: &str) -> Result<()> {
        let payload = serde_json::to_string(&json!([id]))?;
        self.call_rpc("Ok9j9b", &payload).await?;
        Ok(())
    }

    /// Download an image returned by Gemini using the authenticated session cookies.
    pub async fn download_image(&self, url: &str, dest: &Path) -> Result<()> {
        let full_url = if url.contains("googleusercontent.com") && !url.contains("=s") {
            format!("{url}=s0")
        } else {
            url.to_string()
        };
        let resp = self
            .http
            .get(&full_url)
            .headers(base_headers(&self.credentials())?)
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(BardError::Protocol(format!(
                "image download failed (HTTP {})",
                resp.status()
            )));
        }
        let bytes = resp.bytes().await?;
        if let Some(parent) = dest.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        tokio::fs::write(dest, &bytes).await?;
        Ok(())
    }
}

pub fn normalize_cid(cid: &str) -> String {
    let trimmed = cid.trim();
    if trimmed.starts_with("c_") {
        trimmed.to_string()
    } else {
        format!("c_{trimmed}")
    }
}

fn parse_thinking_support(root: &Value) -> Vec<String> {
    let mut names = Vec::new();
    if let Some(entries) = root
        .get(24)
        .and_then(|v| v.get(1))
        .and_then(|v| v.as_array())
    {
        for entry in entries {
            let has_levels = entry
                .get(1)
                .and_then(|v| v.as_array())
                .map(|a| !a.is_empty())
                .unwrap_or(false);
            if has_levels {
                if let Some(name) = entry
                    .get(0)
                    .and_then(|v| v.get(4))
                    .and_then(|v| v.as_str())
                {
                    names.push(name.to_ascii_lowercase());
                }
            }
        }
    }
    names
}

fn resolve_thinking_variants(
    base_id: &str,
    name: &str,
    label: &str,
    raw_model: &Value,
    thinking_supported: &[String],
) -> Vec<ThinkingVariant> {
    // Known Gemini 4 Neon thinking-level hex IDs observed from `otAQ7b` / `WIZ_global_data`
    if base_id == "e6fa609c3fa255c0" {
        return vec![
            ThinkingVariant {
                level: ThinkingLevel::Low,
                model_id: "e6fa609c3fa255c0".to_string(),
            },
            ThinkingVariant {
                level: ThinkingLevel::Medium,
                model_id: "9d8ca3786ebdfbea".to_string(),
            },
            ThinkingVariant {
                level: ThinkingLevel::High,
                model_id: "797f3d0293f288ad".to_string(),
            },
        ];
    }

    // Check if the model exposes thinking-level support in `otAQ7b`
    let supports = thinking_supported.iter().any(|s| {
        s.contains(&name.to_ascii_lowercase()) || s.contains(&label.to_ascii_lowercase())
    });
    if supports {
        let mut variants = vec![ThinkingVariant {
            level: ThinkingLevel::Low,
            model_id: base_id.to_string(),
        }];
        if let Some(related) = raw_model.get(6).and_then(|v| v.as_array()) {
            let ids: Vec<&str> = related.iter().filter_map(|v| v.as_str()).collect();
            if ids.len() == 3 {
                variants.push(ThinkingVariant {
                    level: ThinkingLevel::Medium,
                    model_id: ids[0].to_string(),
                });
                variants.push(ThinkingVariant {
                    level: ThinkingLevel::High,
                    model_id: ids[2].to_string(),
                });
            }
        }
        return variants;
    }

    Vec::new()
}
