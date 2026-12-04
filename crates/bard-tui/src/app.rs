use crate::action::{
    Action, AppEvent, ConnectionState, CopyTarget, EditOp, ExitSummary, Focus, Op, OverlayKind,
    QuitState, ReqId, Slot, ThoughtsMode, Toast, TuiOptions, TurnId,
};
use crate::composer::{Composer, SLASH_COMMANDS};
use crate::fuzzy::{expand_tilde, sanitize_single_line};
use crate::layout::{rect_contains, Breakpoint, ClickTarget, FrameLayout};
use crate::overlays::{
    gem_picker_items, AttachOverlayState, ConfirmDeleteState, GemOverlayState, HelpOverlayState,
    MemoriesOverlayState, ModelOverlayState, Overlay, PaletteState, RenameOverlayState,
    SearchOverlayState,
};
use crate::render;
use crate::sidebar::Sidebar;
use crate::terminal::TerminalGuard;
use crate::theme::{Icons, Theme};
use crate::transcript::Transcript;
use anyhow::Result;
use bard_core::auth::browser::import_browser_candidates;
use bard_core::config::{history_path, AppConfig, LocalState};
use bard_core::{
    AccountInfo, BrowserChoice, ConversationContext, Credentials, GeminiClient, Gem, MemoryItem,
    ModelCatalog, SendRequest, StreamEvent, ThinkingLevel,
};
use bard_ui::copy_to_clipboard;
use crossterm::event::{
    Event, EventStream as TermEventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers,
    MouseButton, MouseEvent, MouseEventKind,
};
use futures_util::StreamExt;
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio::task::AbortHandle;

pub struct StreamHandle {
    pub turn_id: TurnId,
    pub abort: AbortHandle,
    pub started: Instant,
}

enum PendingHostOp {
    Suspend,
    OpenEditor,
    SetMouse(bool),
    ForceRedraw,
}

pub struct App {
    pub client: Option<GeminiClient>,
    pub conn_state: ConnectionState,
    pub config: AppConfig,
    tx: mpsc::UnboundedSender<AppEvent>,

    // Session state
    pub context: ConversationContext,
    pub title: Option<String>,
    pub model_query: Option<String>,
    pub thinking: Option<ThinkingLevel>,
    pub resolved_model_id: Option<String>,
    pub resolved_model_label: String,
    pub gem_id: Option<String>,
    pub gem_name: Option<String>,
    pub pending_gem_query: Option<String>,
    pub temporary: bool,
    pub save_images_dir: Option<PathBuf>,

    // Loading flags for transparent user status
    pub loading_conversation: bool,
    pub loading_models: bool,
    pub last_cookie_refresh: Instant,
    cookie_refresh_inflight: bool,

    // Cached remote catalogs
    pub models_catalog: Option<ModelCatalog>,
    pub gems: Vec<Gem>,
    pub memories: Vec<MemoryItem>,
    pub account: Option<AccountInfo>,

    // UI Components
    pub transcript: Transcript,
    pub composer: Composer,
    pub sidebar: Sidebar,
    pub overlay: Option<Overlay>,
    pub focus: Focus,
    pub sidebar_open: bool,
    pub last_breakpoint: Option<Breakpoint>,
    pub layout: FrameLayout,

    // Live tasks & feedback
    pub stream: Option<StreamHandle>,
    pub queued_prompt: Option<String>,
    pub inflight: HashMap<Slot, ReqId>,
    pub toast: Option<Toast>,
    pub recent_palette_ids: Vec<String>,

    // Theme & runtime flags
    pub theme: Theme,
    pub icons: Icons,
    pub keyboard_enhanced: bool,
    pub mouse_enabled: bool,
    pub spinner_tick: u64,
    pub dirty: bool,
    pub quit: QuitState,
    seq: u64,
    host_op: Option<PendingHostOp>,
    temp_deleted: bool,
}

impl App {
    pub fn new(
        config: AppConfig,
        opts: TuiOptions,
        tx: mpsc::UnboundedSender<AppEvent>,
        keyboard_enhanced: bool,
        mouse_enabled: bool,
    ) -> Self {
        let theme = Theme::from_name(&config.ui.theme);
        let icons = Icons::from_name(&config.ui.icons);
        let thoughts_mode = ThoughtsMode::from_config(
            &config.ui.thoughts,
            config.show_thoughts,
            opts.show_thoughts_override,
        );

        let mut composer = Composer::new();
        if let Ok(hp) = history_path() {
            composer.load_history(&hp);
        }

        let local_state = LocalState::load();
        let mut sidebar = Sidebar::default();
        sidebar.set_initial_cached(local_state.cached_conversations);
        sidebar.loading = true;

        let initial_label = opts
            .initial_model
            .clone()
            .unwrap_or_else(|| "Auto".to_string());

        let has_initial_cid = !opts.initial_context.is_empty();

        let mut app = Self {
            client: None,
            conn_state: ConnectionState::Connecting {
                stage: "Connecting to gemini.google.com…".into(),
            },
            config: config.clone(),
            tx,
            context: opts.initial_context,
            title: opts.initial_title,
            model_query: opts.initial_model,
            thinking: opts.initial_thinking,
            resolved_model_id: None,
            resolved_model_label: initial_label,
            gem_id: None,
            gem_name: None,
            pending_gem_query: opts.initial_gem_query,
            temporary: opts.temporary,
            save_images_dir: opts.save_images_dir,
            loading_conversation: has_initial_cid,
            loading_models: false,
            last_cookie_refresh: Instant::now(),
            cookie_refresh_inflight: false,
            models_catalog: None,
            gems: Vec::new(),
            memories: Vec::new(),
            account: None,
            transcript: Transcript::new(thoughts_mode, config.ui.max_width),
            composer,
            sidebar,
            overlay: None,
            focus: Focus::Composer,
            sidebar_open: config.ui.sidebar != "never",
            last_breakpoint: None,
            layout: FrameLayout::default(),
            stream: None,
            queued_prompt: None,
            inflight: HashMap::new(),
            toast: None,
            recent_palette_ids: Vec::new(),
            theme,
            icons,
            keyboard_enhanced,
            mouse_enabled,
            spinner_tick: 0,
            dirty: true,
            quit: QuitState::Running,
            seq: 1,
            host_op: None,
            temp_deleted: false,
        };

        // Start async connection immediately without blocking frame 1
        app.start_connect();
        app
    }

    pub fn account_email(&self) -> Option<String> {
        self.account
            .as_ref()
            .and_then(|a| a.email.clone())
            .or_else(|| self.client.as_ref().and_then(|c| c.tokens().email))
    }

    /// Concise, user-facing description of what network operation the TUI is
    /// currently waiting on (if any).
    pub fn waiting_summary(&self) -> Option<String> {
        if let ConnectionState::Connecting { ref stage } = self.conn_state {
            return Some(stage.clone());
        }
        if self.loading_conversation {
            return Some("Loading conversation…".to_string());
        }
        if let Some(ref g) = self.pending_gem_query {
            return Some(format!("Activating Gem \"{g}\"…"));
        }
        match (self.loading_models, self.sidebar.loading) {
            (true, true) => Some("Loading models & conversations…".to_string()),
            (true, false) => Some("Loading models…".to_string()),
            (false, true) => Some("Syncing conversations…".to_string()),
            (false, false) => None,
        }
    }

    fn start_connect(&mut self) {
        let req = self.issue_req(Slot::Connect);
        self.conn_state = ConnectionState::Connecting {
            stage: "Loading credentials…".into(),
        };
        let cfg = self.config.clone();
        let tx = self.tx.clone();

        tokio::spawn(async move {
            let creds = match Credentials::load() {
                Ok(c) => c,
                Err(_) => {
                    let _ = tx.send(AppEvent::ConnectProgress {
                        req,
                        stage: "Importing session from browser…".into(),
                    });
                    let choice = BrowserChoice::parse(&cfg.browser).unwrap_or(BrowserChoice::Auto);
                    match import_browser_candidates(choice) {
                        Ok(mut list) if !list.is_empty() => list.remove(0),
                        Ok(_) => {
                            let _ = tx.send(AppEvent::ConnectFailed {
                                req,
                                err: "No browser session found — run `bard-cli auth login`".into(),
                            });
                            return;
                        }
                        Err(e) => {
                            let _ = tx.send(AppEvent::ConnectFailed {
                                req,
                                err: e.to_string(),
                            });
                            return;
                        }
                    }
                }
            };

            let tx_prog = tx.clone();
            match GeminiClient::connect_with_progress(creds, &cfg, |stage| {
                let _ = tx_prog.send(AppEvent::ConnectProgress {
                    req,
                    stage: stage.to_string(),
                });
            })
            .await
            {
                Ok(client) => {
                    let _ = tx.send(AppEvent::Connected { req, client });
                }
                Err(e) => {
                    let _ = tx.send(AppEvent::ConnectFailed {
                        req,
                        err: e.to_string(),
                    });
                }
            }
        });
    }

    fn next_id(&mut self) -> u64 {
        let id = self.seq;
        self.seq += 1;
        id
    }

    fn issue_req(&mut self, slot: Slot) -> ReqId {
        let id = self.next_id();
        self.inflight.insert(slot, id);
        id
    }

    fn is_current_req(&self, slot: Slot, req: ReqId) -> bool {
        self.inflight.get(&slot) == Some(&req)
    }

    pub fn animating(&self) -> bool {
        let overlay_loading = match &self.overlay {
            Some(Overlay::Model(s)) => s.loading,
            Some(Overlay::Gem(s)) => s.loading,
            Some(Overlay::Search(s)) => s.loading || s.pending_dispatch,
            Some(Overlay::Memories(s)) => s.loading,
            Some(Overlay::Account) => self.account.is_none(),
            _ => false,
        };
        matches!(self.conn_state, ConnectionState::Connecting { .. })
            || self.stream.is_some()
            || self.sidebar.loading
            || self.sidebar.loading_more
            || self.loading_conversation
            || self.loading_models
            || self.pending_gem_query.is_some()
            || overlay_loading
            || self.toast.is_some()
            || matches!(self.quit, QuitState::ArmedAt(_))
    }

    pub fn set_toast(&mut self, toast: Toast) {
        self.toast = Some(toast);
        self.dirty = true;
    }

    // -------------------------------------------------------------------------
    // Async Background Fetches
    // -------------------------------------------------------------------------

    fn fetch_models(&mut self) {
        let Some(mut client) = self.client.clone() else {
            return;
        };
        self.loading_models = true;
        let req = self.issue_req(Slot::Models);
        let tx = self.tx.clone();
        tokio::spawn(async move {
            if let Ok(catalog) = client.list_models().await {
                let _ = tx.send(AppEvent::Models { req, catalog });
            }
        });
    }

    fn fetch_conversations(&mut self, append: bool) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let token = if append {
            match self.sidebar.next_page_token.clone() {
                Some(t) => Some(t),
                None => return,
            }
        } else {
            None
        };
        if append {
            self.sidebar.loading_more = true;
        } else {
            self.sidebar.loading = true;
        }
        let req = self.issue_req(Slot::ConvPage);
        let tx = self.tx.clone();
        tokio::spawn(async move {
            match client.list_conversations(30, token.as_deref()).await {
                Ok(page) => {
                    let _ = tx.send(AppEvent::ConvPage { req, page, append });
                }
                Err(e) => {
                    let _ = tx.send(AppEvent::ConvPageErr {
                        req,
                        err: e.to_string(),
                    });
                }
            }
        });
    }

    fn load_conversation(&mut self, cid: &str) {
        self.loading_conversation = true;
        let Some(client) = self.client.clone() else {
            return;
        };
        let req = self.issue_req(Slot::ConvLoad);
        let cid_owned = cid.to_string();
        let tx = self.tx.clone();
        tokio::spawn(async move {
            match client.get_conversation(&cid_owned, 60).await {
                Ok(detail) => {
                    let _ = tx.send(AppEvent::ConvLoaded {
                        req,
                        cid: cid_owned,
                        detail,
                    });
                }
                Err(e) => {
                    let _ = tx.send(AppEvent::ConvLoadErr {
                        req,
                        err: e.to_string(),
                    });
                }
            }
        });
    }

    fn fetch_gems(&mut self) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let req = self.issue_req(Slot::Gems);
        let tx = self.tx.clone();
        tokio::spawn(async move {
            if let Ok(gems) = client.list_gems().await {
                let _ = tx.send(AppEvent::Gems { req, gems });
            }
        });
    }

    fn resolve_initial_gem(&mut self, query: String) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let req = self.issue_req(Slot::GemResolve);
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let result = client.resolve_gem(&query).await.map_err(|e| e.to_string());
            let _ = tx.send(AppEvent::GemResolved { req, result });
        });
    }

    fn fetch_memories(&mut self) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let req = self.issue_req(Slot::Memories);
        let tx = self.tx.clone();
        tokio::spawn(async move {
            if let Ok(items) = client.list_memories().await {
                let _ = tx.send(AppEvent::Memories { req, items });
            }
        });
    }

    fn fetch_account(&mut self) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let req = self.issue_req(Slot::Account);
        let tx = self.tx.clone();
        tokio::spawn(async move {
            if let Ok(info) = client.account_info().await {
                let _ = tx.send(AppEvent::Account { req, info });
            }
        });
    }

    fn dispatch_search(&mut self, query: String) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let req = self.issue_req(Slot::Search);
        let tx = self.tx.clone();
        tokio::spawn(async move {
            match client.search_conversations(&query, 20).await {
                Ok(hits) => {
                    let _ = tx.send(AppEvent::SearchHits { req, hits });
                }
                Err(e) => {
                    let _ = tx.send(AppEvent::SearchErr {
                        req,
                        err: e.to_string(),
                    });
                }
            }
        });
    }

    fn fetch_search_preview(&mut self, cid: String) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let req = self.issue_req(Slot::Preview);
        let tx = self.tx.clone();
        tokio::spawn(async move {
            if let Ok(detail) = client.get_conversation(&cid, 4).await {
                let _ = tx.send(AppEvent::Preview { req, cid, detail });
            }
        });
    }

    fn spawn_cookie_refresh(&mut self, notify_user: bool) {
        if self.cookie_refresh_inflight {
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        self.cookie_refresh_inflight = true;
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let res = client
                .refresh_cookies()
                .await
                .map(|o| o.cookies_updated)
                .map_err(|e| e.to_string());
            if notify_user || res.is_ok() {
                let _ = tx.send(AppEvent::CookiesRefreshed { result: res });
            }
        });
    }

    // -------------------------------------------------------------------------
    // Tick & Event Handling
    // -------------------------------------------------------------------------

    pub fn on_tick(&mut self) {
        self.spinner_tick = self.spinner_tick.wrapping_add(1);

        if let Some(ref t) = self.toast {
            if t.is_expired() {
                self.toast = None;
                self.dirty = true;
            }
        }

        if let QuitState::ArmedAt(at) = self.quit {
            if at.elapsed() >= Duration::from_secs(2) {
                self.quit = QuitState::Running;
                self.dirty = true;
            }
        }

        // Update debounced server search (250 ms)
        if let Some(Overlay::Search(ref mut st)) = self.overlay {
            if st.pending_dispatch {
                if let Some(at) = st.last_edit {
                    if at.elapsed() >= Duration::from_millis(250) {
                        st.pending_dispatch = false;
                        let q = st.query.trim().to_string();
                        if q.is_empty() {
                            st.hits.clear();
                            st.loading = false;
                        } else {
                            st.loading = true;
                            self.dispatch_search(q);
                        }
                        self.dirty = true;
                    }
                }
            }
        }

        if self.stream.is_some() {
            self.transcript.bump_streaming_headers();
            self.dirty = true;
        } else if self.animating() {
            self.dirty = true;
        }
    }

    pub fn on_event(&mut self, ev: AppEvent) {
        self.dirty = true;
        match ev {
            AppEvent::ConnectProgress { req, stage } => {
                if !self.is_current_req(Slot::Connect, req) {
                    return;
                }
                self.conn_state = ConnectionState::Connecting { stage };
            }
            AppEvent::Connected { req, client } => {
                if !self.is_current_req(Slot::Connect, req) {
                    return;
                }
                self.client = Some(client);
                self.conn_state = ConnectionState::Connected;
                self.last_cookie_refresh = Instant::now();

                self.fetch_models();
                self.fetch_conversations(false);
                self.fetch_account();

                if !self.context.is_empty() {
                    let cid = self.context.cid.clone();
                    self.load_conversation(&cid);
                }
                if let Some(q) = self.pending_gem_query.clone() {
                    self.resolve_initial_gem(q);
                }
                // Flush any prompt queued while connecting
                if self.stream.is_none() {
                    if let Some(prompt) = self.queued_prompt.take() {
                        let files: Vec<PathBuf> = self
                            .composer
                            .attachments
                            .drain(..)
                            .map(|c| c.path)
                            .collect();
                        self.start_turn(prompt, files);
                    }
                }
            }
            AppEvent::ConnectFailed { req, err } => {
                if !self.is_current_req(Slot::Connect, req) {
                    return;
                }
                self.sidebar.loading = false;
                self.loading_conversation = false;
                self.loading_models = false;
                self.conn_state = ConnectionState::Failed(err.clone());
                self.set_toast(Toast::error(err));
            }
            AppEvent::GemResolved { req, result } => {
                if !self.is_current_req(Slot::GemResolve, req) {
                    return;
                }
                self.pending_gem_query = None;
                match result {
                    Ok(gem) => {
                        self.gem_id = Some(gem.id);
                        self.gem_name = Some(gem.name.clone());
                        self.set_toast(Toast::ok(format!("Gem: {}", gem.name)));
                    }
                    Err(e) => {
                        self.set_toast(Toast::error(format!("Gem failed: {e}")));
                    }
                }
            }
            AppEvent::CookiesRefreshed { result } => {
                self.cookie_refresh_inflight = false;
                self.last_cookie_refresh = Instant::now();
                match result {
                    Ok(true) => self.set_toast(Toast::ok("Session cookies refreshed")),
                    Ok(false) => {}
                    Err(e) => self.set_toast(Toast::error(format!("Refresh failed: {e}"))),
                }
            }
            AppEvent::Stream { turn, ev } => {
                if self.stream.as_ref().map(|s| s.turn_id) != Some(turn) {
                    return;
                }
                match ev {
                    StreamEvent::Metadata { cid, rid, rcid } => {
                        self.context = ConversationContext { cid, rid, rcid };
                    }
                    StreamEvent::ThoughtDelta { delta } => {
                        self.transcript.append_thought_delta(turn, &delta);
                    }
                    StreamEvent::TextDelta { delta } => {
                        self.transcript.append_text_delta(turn, &delta);
                    }
                    StreamEvent::Done(res) => {
                        if !res.context.is_empty() {
                            self.context = res.context.clone();
                        }
                        if res.title.is_some() {
                            self.title = res.title.clone();
                        }
                        let save_dir = self.save_images_dir.clone();
                        let images = res.images.clone();
                        self.transcript.finish_assistant_turn(turn, res, true);
                        self.stream = None;

                        if !self.temporary && !self.context.is_empty() {
                            self.persist_local_state();
                            self.fetch_conversations(false);
                        }

                        if let Some(dir) = save_dir {
                            for (idx, img) in images.into_iter().enumerate() {
                                let dest = dir.join(format!(
                                    "gemini_{}_{}.png",
                                    chrono::Utc::now().timestamp(),
                                    idx + 1
                                ));
                                self.spawn_save_image(img.url, dest);
                            }
                        }

                        // Auto-send queued follow-up on normal Done
                        if let Some(next_prompt) = self.queued_prompt.take() {
                            self.start_turn(next_prompt, Vec::new());
                        }
                    }
                }
            }
            AppEvent::StreamErr { turn, err } => {
                if self.stream.as_ref().map(|s| s.turn_id) != Some(turn) {
                    return;
                }
                self.transcript.fail_assistant_turn(turn, err);
                self.stream = None;
                self.return_queued_to_composer();
            }
            AppEvent::ConvPage { req, page, append } => {
                if !self.is_current_req(Slot::ConvPage, req) {
                    return;
                }
                if append {
                    self.sidebar.append_page(page.items, page.next_page_token);
                } else {
                    self.sidebar.replace_page(page.items, page.next_page_token);
                    self.persist_local_state();
                }
                if !self.context.is_empty() {
                    self.sidebar.select_by_id(&self.context.cid);
                }
            }
            AppEvent::ConvPageErr { req, err } => {
                if !self.is_current_req(Slot::ConvPage, req) {
                    return;
                }
                self.sidebar.loading = false;
                self.sidebar.loading_more = false;
                self.set_toast(Toast::error(format!("Chats failed: {err}")));
            }
            AppEvent::ConvLoaded { req, cid, detail } => {
                if !self.is_current_req(Slot::ConvLoad, req) {
                    return;
                }
                self.loading_conversation = false;
                self.context = detail.last_context();
                if self.context.cid.is_empty() {
                    self.context.cid = cid;
                }
                self.title = detail.title.clone().or_else(|| {
                    self.sidebar
                        .conversations
                        .iter()
                        .find(|c| c.id == self.context.cid)
                        .map(|c| c.title.clone())
                });
                self.transcript.load_conversation(&detail);
                self.persist_local_state();
            }
            AppEvent::ConvLoadErr { req, err } => {
                if !self.is_current_req(Slot::ConvLoad, req) {
                    return;
                }
                self.loading_conversation = false;
                self.set_toast(Toast::error(format!("Load failed: {err}")));
            }
            AppEvent::SearchHits { req, hits } => {
                if !self.is_current_req(Slot::Search, req) {
                    return;
                }
                if let Some(Overlay::Search(ref mut st)) = self.overlay {
                    st.hits = hits;
                    st.loading = false;
                    st.selected = 0;
                    st.preview_cid = None;
                    st.preview_detail = None;
                }
            }
            AppEvent::SearchErr { req, err } => {
                if !self.is_current_req(Slot::Search, req) {
                    return;
                }
                if let Some(Overlay::Search(ref mut st)) = self.overlay {
                    st.loading = false;
                }
                self.set_toast(Toast::error(format!("Search failed: {err}")));
            }
            AppEvent::Preview { req, cid, detail } => {
                if !self.is_current_req(Slot::Preview, req) {
                    return;
                }
                if let Some(Overlay::Search(ref mut st)) = self.overlay {
                    st.preview_cid = Some(cid);
                    st.preview_detail = Some(detail);
                }
            }
            AppEvent::Models { req, catalog } => {
                if !self.is_current_req(Slot::Models, req) {
                    return;
                }
                self.loading_models = false;
                if let Some((id, label)) =
                    catalog.resolve(self.model_query.as_deref(), self.thinking)
                {
                    self.resolved_model_id = Some(id);
                    self.resolved_model_label = label;
                } else if let Some(def) = catalog.default_model() {
                    self.resolved_model_id = Some(def.id.clone());
                    self.resolved_model_label = def.label.clone();
                }
                self.models_catalog = Some(catalog);
                if let Some(Overlay::Model(ref mut st)) = self.overlay {
                    st.loading = false;
                }
            }
            AppEvent::Gems { req, gems } => {
                if !self.is_current_req(Slot::Gems, req) {
                    return;
                }
                self.gems = gems;
                if let Some(Overlay::Gem(ref mut st)) = self.overlay {
                    st.loading = false;
                }
            }
            AppEvent::Memories { req, items } => {
                if !self.is_current_req(Slot::Memories, req) {
                    return;
                }
                self.memories = items;
                if let Some(Overlay::Memories(ref mut st)) = self.overlay {
                    st.loading = false;
                }
            }
            AppEvent::Account { req, info } => {
                if !self.is_current_req(Slot::Account, req) {
                    return;
                }
                self.account = Some(info);
            }
            AppEvent::OpDone { op, result } => match result {
                Ok(()) => match op {
                    Op::Rename(cid, new_title) => {
                        if self.context.cid == cid {
                            self.title = Some(new_title.clone());
                        }
                        if let Some(c) = self.sidebar.conversations.iter_mut().find(|c| c.id == cid)
                        {
                            c.title = new_title.clone();
                        }
                        self.set_toast(Toast::ok(format!("Renamed to \"{new_title}\"")));
                    }
                    Op::Pin(cid, pinned) => {
                        if let Some(c) = self.sidebar.conversations.iter_mut().find(|c| c.id == cid)
                        {
                            c.pinned = pinned;
                        }
                        self.set_toast(Toast::ok(if pinned { "Pinned" } else { "Unpinned" }));
                    }
                    Op::Delete(cid) => {
                        self.sidebar.conversations.retain(|c| c.id != cid);
                        self.sidebar.clamp_selection();
                        if self.context.cid == cid {
                            self.context = ConversationContext::default();
                            self.title = None;
                            self.transcript.clear();
                        }
                        self.persist_local_state();
                        self.set_toast(Toast::ok("Conversation deleted"));
                    }
                    Op::CreateMemory => {
                        self.set_toast(Toast::ok("Memory saved"));
                        self.fetch_memories();
                    }
                    Op::DeleteMemory(id) => {
                        self.memories.retain(|m| m.id != id);
                        self.set_toast(Toast::ok("Memory deleted"));
                    }
                    Op::SaveImage(path) => {
                        self.set_toast(Toast::ok(format!("Saved {}", path.display())));
                    }
                },
                Err(e) => {
                    self.set_toast(Toast::error(e));
                }
            },
        }
    }

    // -------------------------------------------------------------------------
    // Terminal Input Routing
    // -------------------------------------------------------------------------

    pub fn on_terminal(&mut self, ev: Event) {
        self.dirty = true;
        match ev {
            Event::Resize(_, _) => {}
            Event::Paste(text) => {
                if self.overlay.is_none() && self.focus == Focus::Composer {
                    self.composer.handle_paste(&text);
                }
            }
            Event::Mouse(me) => self.handle_mouse(me),
            Event::Key(key) => {
                if key.kind != KeyEventKind::Press {
                    return;
                }
                self.handle_key(key);
            }
            _ => {}
        }
    }

    fn handle_mouse(&mut self, me: MouseEvent) {
        if self.overlay.is_some() {
            if matches!(me.kind, MouseEventKind::Down(MouseButton::Left)) {
                // Ignore clicks outside overlays for now; Esc closes
            }
            return;
        }

        let col = me.column;
        let row = me.row;

        match me.kind {
            MouseEventKind::ScrollUp => {
                if self.layout.sidebar_visible && rect_contains(self.layout.sidebar, col, row) {
                    self.sidebar.move_selection(-3);
                } else if rect_contains(self.layout.transcript, col, row) {
                    self.transcript.scroll_by(-3);
                }
            }
            MouseEventKind::ScrollDown => {
                if self.layout.sidebar_visible && rect_contains(self.layout.sidebar, col, row) {
                    if self.sidebar.move_selection(3) {
                        self.fetch_conversations(true);
                    }
                } else if rect_contains(self.layout.transcript, col, row) {
                    self.transcript.scroll_by(3);
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                if let Some(target) = self.layout.hit_test(col, row).cloned() {
                    match target {
                        ClickTarget::SidebarRow(idx) => {
                            self.sidebar.selected = idx;
                            if let Some(conv) = self.sidebar.selected_conversation().cloned() {
                                self.update(Action::OpenConversation(conv.id));
                            }
                            return;
                        }
                        ClickTarget::EmptyRecentRow(idx) => {
                            if let Some(conv) = self.sidebar.conversations.get(idx).cloned() {
                                self.update(Action::OpenConversation(conv.id));
                            }
                            return;
                        }
                        ClickTarget::ToggleBlock(id) => {
                            self.update(Action::ToggleBlockById(id));
                            return;
                        }
                        ClickTarget::CopyBlock(id) => {
                            if let Some((text, kind)) =
                                self.transcript.extract_copy_block_by_id(id)
                            {
                                self.copy_with_toast(&text, kind);
                            }
                            return;
                        }
                        ClickTarget::RemoveChip(idx) => {
                            self.update(Action::Detach(idx));
                            return;
                        }
                        ClickTarget::ScrollToBottom => {
                            self.update(Action::Bottom);
                            return;
                        }
                    }
                }

                // Focus clicked pane
                if self.layout.sidebar_visible && rect_contains(self.layout.sidebar, col, row) {
                    self.focus = Focus::Sidebar;
                } else if rect_contains(self.layout.composer_input, col, row)
                    || rect_contains(self.layout.composer_rule, col, row)
                {
                    self.focus = Focus::Composer;
                } else if rect_contains(self.layout.transcript, col, row) {
                    self.focus = Focus::Transcript;
                    self.transcript.ensure_cursor_on_focus();
                }
            }
            _ => {}
        }
    }

    fn handle_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);

        // Reset double-Ctrl-C arm on any non-Ctrl-C key
        if !(ctrl && key.code == KeyCode::Char('c')) && matches!(self.quit, QuitState::ArmedAt(_)) {
            self.quit = QuitState::Running;
        }

        // Universal Ctrl+Z suspend & Ctrl+L redraw
        if ctrl && key.code == KeyCode::Char('z') {
            self.update(Action::Suspend);
            return;
        }
        if ctrl && key.code == KeyCode::Char('l') {
            self.update(Action::Redraw);
            return;
        }

        // Overlay captures input first
        if self.overlay.is_some() {
            self.handle_overlay_key(key);
            return;
        }

        // Global shortcuts (work from any focus)
        if ctrl && !alt {
            match key.code {
                KeyCode::Char('c') => {
                    self.update(Action::Interrupt);
                    return;
                }
                KeyCode::Char('p') => {
                    self.update(Action::OpenOverlay(OverlayKind::Palette));
                    return;
                }
                KeyCode::Char('n') => {
                    self.update(Action::NewChat);
                    return;
                }
                KeyCode::Char('b') => {
                    self.update(Action::ToggleSidebar);
                    return;
                }
                KeyCode::Char('f') => {
                    self.update(Action::OpenOverlay(OverlayKind::Search));
                    return;
                }
                KeyCode::Char('t') => {
                    self.update(Action::OpenOverlay(OverlayKind::Model));
                    return;
                }
                KeyCode::Char('g') => {
                    self.update(Action::OpenEditor);
                    return;
                }
                KeyCode::Char('y') => {
                    self.update(Action::Copy(CopyTarget::LastCodeBlock));
                    return;
                }
                KeyCode::Char('r') => {
                    self.update(Action::Reconnect);
                    return;
                }
                _ => {}
            }
        }

        if key.code == KeyCode::F(1) {
            self.update(Action::OpenOverlay(OverlayKind::Help));
            return;
        }

        // Focus-specific routing
        match self.focus {
            Focus::Composer => self.handle_composer_key(key, ctrl, alt, shift),
            Focus::Transcript => self.handle_transcript_key(key, ctrl),
            Focus::Sidebar => self.handle_sidebar_key(key, ctrl),
        }
    }

    fn handle_composer_key(&mut self, key: KeyEvent, ctrl: bool, alt: bool, shift: bool) {
        // Pending drag-and-drop file attachment confirmation
        if let Some(drop_path) = self.composer.pending_drop_file.clone() {
            match key.code {
                KeyCode::Enter => {
                    self.composer.pending_drop_file = None;
                    self.update(Action::Attach(vec![drop_path]));
                    return;
                }
                KeyCode::Esc => {
                    self.composer.pending_drop_file = None;
                    return;
                }
                _ => {
                    self.composer.pending_drop_file = None;
                }
            }
        }

        // Active completion popup navigation
        if self.composer.popup.is_some() {
            match key.code {
                KeyCode::Up => {
                    self.composer.popup_move(-1);
                    return;
                }
                KeyCode::Down => {
                    self.composer.popup_move(1);
                    return;
                }
                KeyCode::Tab => {
                    if let Some(name) = self.composer.accept_completion() {
                        self.set_toast(Toast::ok(format!("Attached {name}")));
                    }
                    return;
                }
                KeyCode::Enter if !shift && !alt => {
                    if let Some(name) = self.composer.accept_completion() {
                        self.set_toast(Toast::ok(format!("Attached {name}")));
                    } else if self.composer.lines.len() == 1
                        && self.composer.lines[0].trim().starts_with('/')
                    {
                        // Slash command with no required args can run immediately if already exact
                        let trimmed = self.composer.lines[0].trim();
                        if matches!(
                            trimmed,
                            "/new"
                                | "/model"
                                | "/gem"
                                | "/attach"
                                | "/thoughts"
                                | "/temp"
                                | "/search"
                                | "/memories"
                                | "/pin"
                                | "/delete"
                                | "/mouse"
                                | "/account"
                                | "/help"
                                | "/exit"
                        ) {
                            self.update(Action::Submit);
                        }
                    }
                    return;
                }
                KeyCode::Esc => {
                    self.composer.popup = None;
                    return;
                }
                _ => {}
            }
        }

        match key.code {
            KeyCode::Esc => self.update(Action::Back),
            KeyCode::Tab => self.update(Action::FocusNext),
            KeyCode::BackTab => self.update(Action::FocusPrev),
            KeyCode::Enter if shift || alt => self.composer.apply(EditOp::InsertNewline),
            KeyCode::Char('j') if ctrl => self.composer.apply(EditOp::InsertNewline),
            KeyCode::Enter => self.update(Action::Submit),
            KeyCode::Char('d') if ctrl => {
                if self.composer.is_empty() {
                    self.update(Action::Quit);
                } else {
                    self.composer.apply(EditOp::Delete);
                }
            }
            KeyCode::Char('a') if ctrl => self.composer.apply(EditOp::MoveLineStart),
            KeyCode::Char('e') if ctrl => self.composer.apply(EditOp::MoveLineEnd),
            KeyCode::Char('k') if ctrl => self.composer.apply(EditOp::KillToLineEnd),
            KeyCode::Char('u') if ctrl => self.composer.apply(EditOp::KillToLineStart),
            KeyCode::Char('w') if ctrl => self.composer.apply(EditOp::KillWordBack),
            KeyCode::Char('_') | KeyCode::Char('/') if ctrl => self.composer.apply(EditOp::Undo),
            KeyCode::Char('b') if alt => self.composer.apply(EditOp::MoveWordLeft),
            KeyCode::Char('f') if alt => self.composer.apply(EditOp::MoveWordRight),
            KeyCode::Left if alt || ctrl => self.composer.apply(EditOp::MoveWordLeft),
            KeyCode::Right if alt || ctrl => self.composer.apply(EditOp::MoveWordRight),
            KeyCode::Left => self.composer.apply(EditOp::MoveLeft),
            KeyCode::Right => self.composer.apply(EditOp::MoveRight),
            KeyCode::Up => self.composer.apply(EditOp::MoveUp),
            KeyCode::Down => self.composer.apply(EditOp::MoveDown),
            KeyCode::Home => self.composer.apply(EditOp::MoveLineStart),
            KeyCode::End => self.composer.apply(EditOp::MoveLineEnd),
            KeyCode::Backspace => self.composer.apply(EditOp::Backspace),
            KeyCode::Delete => self.composer.apply(EditOp::Delete),
            KeyCode::PageUp => self.transcript.scroll_page(-1),
            KeyCode::PageDown => self.transcript.scroll_page(1),
            KeyCode::Char(c) if !ctrl && !alt => self.composer.apply(EditOp::InsertChar(c)),
            _ => {}
        }
    }

    fn handle_transcript_key(&mut self, key: KeyEvent, ctrl: bool) {
        // Local find bar input mode
        if let Some(ref mut find) = self.transcript.find {
            if find.active_input {
                match key.code {
                    KeyCode::Esc => {
                        self.transcript.close_find();
                        return;
                    }
                    KeyCode::Enter => {
                        find.active_input = false;
                        self.transcript.recompute_find();
                        if self
                            .transcript
                            .find
                            .as_ref()
                            .map(|f| !f.hits.is_empty())
                            .unwrap_or(false)
                        {
                            self.transcript.find_step(0);
                        }
                        return;
                    }
                    KeyCode::Backspace => {
                        find.query.pop();
                        self.transcript.recompute_find();
                        return;
                    }
                    KeyCode::Char(c) if !ctrl => {
                        find.query.push(c);
                        self.transcript.recompute_find();
                        return;
                    }
                    _ => return,
                }
            }
        }

        // Empty-state focusable Recent list navigation
        if self.transcript.is_empty() && !self.sidebar.conversations.is_empty() {
            let max_len = self.sidebar.conversations.len().min(5);
            match key.code {
                KeyCode::Char('j') | KeyCode::Down => {
                    self.transcript.empty_recent_selected =
                        (self.transcript.empty_recent_selected + 1).min(max_len - 1);
                    return;
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    self.transcript.empty_recent_selected =
                        self.transcript.empty_recent_selected.saturating_sub(1);
                    return;
                }
                KeyCode::Enter => {
                    if let Some(c) = self
                        .sidebar
                        .conversations
                        .get(self.transcript.empty_recent_selected)
                        .cloned()
                    {
                        self.update(Action::OpenConversation(c.id));
                    }
                    return;
                }
                KeyCode::Char('i') | KeyCode::Char('a') | KeyCode::Esc => {
                    self.focus = Focus::Composer;
                    return;
                }
                KeyCode::Tab => {
                    self.update(Action::FocusNext);
                    return;
                }
                KeyCode::BackTab => {
                    self.update(Action::FocusPrev);
                    return;
                }
                KeyCode::Char('?') => {
                    self.update(Action::OpenOverlay(OverlayKind::Help));
                    return;
                }
                _ => return,
            }
        }

        match key.code {
            KeyCode::Esc => {
                if self.transcript.find.is_some() {
                    self.transcript.close_find();
                } else {
                    self.update(Action::Back);
                }
            }
            KeyCode::Tab => self.update(Action::FocusNext),
            KeyCode::BackTab => self.update(Action::FocusPrev),
            KeyCode::Char('i') | KeyCode::Char('a') => self.focus = Focus::Composer,
            KeyCode::Char('?') => self.update(Action::OpenOverlay(OverlayKind::Help)),
            KeyCode::Char('j') | KeyCode::Down => self.update(Action::Scroll(1)),
            KeyCode::Char('k') | KeyCode::Up => self.update(Action::Scroll(-1)),
            KeyCode::Char('d') if ctrl => self.update(Action::PageScroll(1)),
            KeyCode::Char('u') if ctrl => self.update(Action::PageScroll(-1)),
            KeyCode::PageDown => self.update(Action::PageScroll(1)),
            KeyCode::PageUp => self.update(Action::PageScroll(-1)),
            KeyCode::Char('g') => self.update(Action::Top),
            KeyCode::Char('G') => self.update(Action::Bottom),
            KeyCode::Char('[') => self.update(Action::PrevTurn),
            KeyCode::Char(']') => self.update(Action::NextTurn),
            KeyCode::Char('{') => self.update(Action::PrevBlock),
            KeyCode::Char('}') => self.update(Action::NextBlock),
            KeyCode::Enter | KeyCode::Char(' ') => self.update(Action::ToggleBlock),
            KeyCode::Char('t') => self.update(Action::ToggleAllThoughts),
            KeyCode::Char('y') => self.update(Action::Copy(CopyTarget::FocusedBlock)),
            KeyCode::Char('Y') => self.update(Action::Copy(CopyTarget::FocusedTurn)),
            KeyCode::Char('e') => {
                if let Some(prompt) = self.transcript.focused_prompt_text() {
                    self.composer.set_text(&prompt);
                    self.focus = Focus::Composer;
                    self.set_toast(Toast::info("Prompt loaded into composer"));
                }
            }
            KeyCode::Char('r') => {
                if let Some(tid) = self.transcript.focused_failed_turn() {
                    self.update(Action::Retry(tid));
                }
            }
            KeyCode::Char('o') => self.update(Action::OpenLink(0)),
            KeyCode::Char('s') => {
                if let Some(imgs) = self.transcript.focused_images() {
                    if let Some(first) = imgs.first() {
                        self.update(Action::SaveImage {
                            url: first.url.clone(),
                            index: 1,
                        });
                    }
                }
            }
            KeyCode::Char('/') => self.update(Action::FindOpen),
            KeyCode::Char('n') => self.update(Action::FindNext),
            KeyCode::Char('N') => self.update(Action::FindPrev),
            _ => {}
        }
    }

    fn handle_sidebar_key(&mut self, key: KeyEvent, ctrl: bool) {
        // Inline rename mode inside the selected sidebar row
        if let Some(ref mut ren) = self.sidebar.inline_rename {
            match key.code {
                KeyCode::Esc => {
                    self.sidebar.inline_rename = None;
                }
                KeyCode::Enter => {
                    let cid = ren.cid.clone();
                    let title = ren.text.trim().to_string();
                    self.sidebar.inline_rename = None;
                    if !title.is_empty() {
                        self.update(Action::ConfirmRename(cid, title));
                    }
                }
                KeyCode::Backspace => {
                    ren.text.pop();
                }
                KeyCode::Char(c) if !ctrl => {
                    ren.text.push(c);
                }
                _ => {}
            }
            return;
        }

        // Instant `/` filter mode
        if self.sidebar.filter_active {
            match key.code {
                KeyCode::Esc => {
                    self.sidebar.filter_active = false;
                    self.sidebar.filter_query.clear();
                    self.sidebar.clamp_selection();
                }
                KeyCode::Enter => {
                    let q = self.sidebar.filter_query.trim().to_string();
                    self.sidebar.filter_active = false;
                    if !q.is_empty() {
                        // Escalate to server-side full history search
                        self.open_search_with_query(q);
                    } else if let Some(conv) = self.sidebar.selected_conversation().cloned() {
                        self.update(Action::OpenConversation(conv.id));
                    }
                }
                KeyCode::Backspace => {
                    self.sidebar.filter_query.pop();
                    self.sidebar.clamp_selection();
                }
                KeyCode::Down => {
                    self.sidebar.move_selection(1);
                }
                KeyCode::Up => {
                    self.sidebar.move_selection(-1);
                }
                KeyCode::Char(c) if !ctrl => {
                    self.sidebar.filter_query.push(c);
                    self.sidebar.clamp_selection();
                }
                _ => {}
            }
            return;
        }

        match key.code {
            KeyCode::Esc | KeyCode::Char('l') | KeyCode::Right => {
                if self.layout.sidebar_is_drawer {
                    self.sidebar_open = false;
                }
                self.focus = Focus::Composer;
            }
            KeyCode::Tab => self.update(Action::FocusNext),
            KeyCode::BackTab => self.update(Action::FocusPrev),
            KeyCode::Char('?') => self.update(Action::OpenOverlay(OverlayKind::Help)),
            KeyCode::Char('j') | KeyCode::Down => {
                if self.sidebar.move_selection(1) {
                    self.fetch_conversations(true);
                }
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.sidebar.move_selection(-1);
            }
            KeyCode::Enter => {
                if let Some(conv) = self.sidebar.selected_conversation().cloned() {
                    self.update(Action::OpenConversation(conv.id));
                }
            }
            KeyCode::Char('/') => {
                self.sidebar.filter_active = true;
            }
            KeyCode::Char('n') => self.update(Action::NewChat),
            KeyCode::Char('p') => {
                if let Some(conv) = self.sidebar.selected_conversation().cloned() {
                    self.update(Action::TogglePin(conv.id));
                }
            }
            KeyCode::Char('r') => {
                self.sidebar.start_inline_rename();
            }
            KeyCode::Char('d') => {
                if let Some(conv) = self.sidebar.selected_conversation().cloned() {
                    self.update(Action::RequestDelete(conv.id));
                }
            }
            _ => {}
        }
    }

    fn handle_overlay_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && key.code == KeyCode::Char('c') {
            self.overlay = None;
            return;
        }

        let Some(mut ov) = self.overlay.take() else {
            return;
        };

        let mut keep = true;
        let mut pending_action: Option<Action> = None;

        match &mut ov {
            Overlay::Palette(st) => {
                let filtered = st.filtered();
                match key.code {
                    KeyCode::Esc => keep = false,
                    KeyCode::Up => {
                        if !filtered.is_empty() {
                            st.selected = st.selected.saturating_sub(1);
                        }
                    }
                    KeyCode::Down => {
                        if !filtered.is_empty() {
                            st.selected = (st.selected + 1).min(filtered.len() - 1);
                        }
                    }
                    KeyCode::Enter => {
                        if let Some(&(idx, _)) = filtered.get(st.selected) {
                            let entry = st.entries[idx].clone();
                            self.recent_palette_ids.retain(|id| id != &entry.id);
                            self.recent_palette_ids.insert(0, entry.id);
                            self.recent_palette_ids.truncate(8);
                            pending_action = Some(entry.action);
                        }
                        keep = false;
                    }
                    KeyCode::Backspace => {
                        st.query.pop();
                        st.selected = 0;
                    }
                    KeyCode::Char(c) if !ctrl => {
                        st.query.push(c);
                        st.selected = 0;
                    }
                    _ => {}
                }
            }

            Overlay::Model(st) => {
                let models = self
                    .models_catalog
                    .as_ref()
                    .map(|c| c.models.clone())
                    .unwrap_or_default();
                let filtered: Vec<usize> = models
                    .iter()
                    .enumerate()
                    .filter(|(_, m)| {
                        let hay = format!("{} {} {}", m.label, m.name, m.description);
                        crate::fuzzy::fuzzy_match(&st.query, &hay).is_some()
                    })
                    .map(|(i, _)| i)
                    .collect();

                match key.code {
                    KeyCode::Esc => keep = false,
                    KeyCode::Up => {
                        st.selected = st.selected.saturating_sub(1);
                    }
                    KeyCode::Down => {
                        if !filtered.is_empty() {
                            st.selected = (st.selected + 1).min(filtered.len() - 1);
                        }
                    }
                    KeyCode::Left | KeyCode::Right => {
                        if let Some(&m_idx) = filtered.get(st.selected) {
                            let variants = &models[m_idx].thinking_variants;
                            if !variants.is_empty() {
                                let mut opts: Vec<Option<ThinkingLevel>> = vec![None];
                                opts.extend(variants.iter().map(|v| Some(v.level)));
                                let cur = opts.iter().position(|o| *o == st.thinking).unwrap_or(0);
                                let next = if key.code == KeyCode::Right {
                                    (cur + 1) % opts.len()
                                } else if cur == 0 {
                                    opts.len() - 1
                                } else {
                                    cur - 1
                                };
                                st.thinking = opts[next];
                            }
                        }
                    }
                    KeyCode::Enter | KeyCode::Char('s') if key.code == KeyCode::Enter || ctrl => {
                        let persist = ctrl && key.code == KeyCode::Char('s');
                        if let Some(&m_idx) = filtered.get(st.selected) {
                            let m = &models[m_idx];
                            let (id, label, effective_thinking) = if let Some(lvl) = st.thinking {
                                if let Some(v) = m.thinking_variants.iter().find(|v| v.level == lvl)
                                {
                                    (
                                        v.model_id.clone(),
                                        format!("{} ({})", m.label, lvl),
                                        Some(lvl),
                                    )
                                } else {
                                    (m.id.clone(), m.label.clone(), None)
                                }
                            } else {
                                (m.id.clone(), m.label.clone(), None)
                            };
                            pending_action = Some(Action::SetModel {
                                model_query: Some(m.label.clone()),
                                model_id: Some(id),
                                model_label: label,
                                thinking: effective_thinking,
                                persist,
                            });
                        }
                        keep = false;
                    }
                    KeyCode::Backspace => {
                        st.query.pop();
                        st.selected = 0;
                    }
                    KeyCode::Char(c) if !ctrl => {
                        st.query.push(c);
                        st.selected = 0;
                    }
                    _ => {}
                }
            }

            Overlay::Gem(st) => {
                let items = gem_picker_items(&self.gems, &st.query);
                match key.code {
                    KeyCode::Esc => keep = false,
                    KeyCode::Up => st.selected = st.selected.saturating_sub(1),
                    KeyCode::Down => {
                        if !items.is_empty() {
                            st.selected = (st.selected + 1).min(items.len() - 1);
                        }
                    }
                    KeyCode::Enter => {
                        if let Some(choice) = items.get(st.selected) {
                            pending_action = Some(Action::SetGem(
                                choice.map(|g| (g.id.clone(), g.name.clone())),
                            ));
                        }
                        keep = false;
                    }
                    KeyCode::Backspace => {
                        st.query.pop();
                        st.selected = 0;
                    }
                    KeyCode::Char(c) if !ctrl => {
                        st.query.push(c);
                        st.selected = 0;
                    }
                    _ => {}
                }
            }

            Overlay::Search(st) => match key.code {
                KeyCode::Esc => keep = false,
                KeyCode::Up => st.selected = st.selected.saturating_sub(1),
                KeyCode::Down => {
                    if !st.hits.is_empty() {
                        st.selected = (st.selected + 1).min(st.hits.len() - 1);
                    }
                }
                KeyCode::Tab => {
                    st.show_preview = !st.show_preview;
                    if st.show_preview {
                        if let Some(hit) = st.hits.get(st.selected) {
                            let cid = hit.conversation_id.clone();
                            if st.preview_cid.as_deref() != Some(cid.as_str()) {
                                self.fetch_search_preview(cid);
                            }
                        }
                    }
                }
                KeyCode::Enter => {
                    if let Some(hit) = st.hits.get(st.selected) {
                        pending_action = Some(Action::OpenConversation(hit.conversation_id.clone()));
                        keep = false;
                    } else if !st.query.trim().is_empty() {
                        st.pending_dispatch = false;
                        st.loading = true;
                        let q = st.query.trim().to_string();
                        self.dispatch_search(q);
                    }
                }
                KeyCode::Backspace => {
                    st.query.pop();
                    st.last_edit = Some(Instant::now());
                    st.pending_dispatch = true;
                }
                KeyCode::Char(c) if !ctrl => {
                    st.query.push(c);
                    st.last_edit = Some(Instant::now());
                    st.pending_dispatch = true;
                }
                _ => {}
            },

            Overlay::Memories(st) => {
                if st.adding {
                    match key.code {
                        KeyCode::Esc => {
                            st.adding = false;
                            st.add_input.clear();
                        }
                        KeyCode::Enter => {
                            let content = st.add_input.trim().to_string();
                            st.adding = false;
                            st.add_input.clear();
                            if !content.is_empty() {
                                pending_action = Some(Action::CreateMemory(content));
                            }
                        }
                        KeyCode::Backspace => {
                            st.add_input.pop();
                        }
                        KeyCode::Char(c) if !ctrl => {
                            st.add_input.push(c);
                        }
                        _ => {}
                    }
                } else {
                    let filtered_ids: Vec<String> = self
                        .memories
                        .iter()
                        .filter(|m| {
                            st.query.trim().is_empty()
                                || crate::fuzzy::fuzzy_match(&st.query, &m.content).is_some()
                        })
                        .map(|m| m.id.clone())
                        .collect();

                    match key.code {
                        KeyCode::Esc => keep = false,
                        KeyCode::Up => {
                            st.selected = st.selected.saturating_sub(1);
                            st.armed_delete_id = None;
                        }
                        KeyCode::Down => {
                            if !filtered_ids.is_empty() {
                                st.selected = (st.selected + 1).min(filtered_ids.len() - 1);
                            }
                            st.armed_delete_id = None;
                        }
                        KeyCode::Char('a') if st.query.is_empty() => {
                            st.adding = true;
                            st.armed_delete_id = None;
                        }
                        KeyCode::Char('d') if st.query.is_empty() => {
                            if let Some(id) = filtered_ids.get(st.selected).cloned() {
                                if st.armed_delete_id.as_deref() == Some(id.as_str()) {
                                    st.armed_delete_id = None;
                                    pending_action = Some(Action::DeleteMemory(id));
                                } else {
                                    st.armed_delete_id = Some(id);
                                }
                            }
                        }
                        KeyCode::Backspace => {
                            st.query.pop();
                            st.selected = 0;
                            st.armed_delete_id = None;
                        }
                        KeyCode::Char(c) if !ctrl => {
                            st.query.push(c);
                            st.selected = 0;
                            st.armed_delete_id = None;
                        }
                        _ => {}
                    }
                }
            }

            Overlay::Attach(st) => match key.code {
                KeyCode::Esc => keep = false,
                KeyCode::Up => st.selected = st.selected.saturating_sub(1),
                KeyCode::Down => {
                    if !st.entries.is_empty() {
                        st.selected = (st.selected + 1).min(st.entries.len() - 1);
                    }
                }
                KeyCode::Char(' ') => {
                    if let Some((_, path, is_dir, _)) = st.entries.get(st.selected) {
                        if !*is_dir {
                            if !st.marked.remove(path) {
                                st.marked.insert(path.clone());
                            }
                        }
                    }
                }
                KeyCode::Enter => {
                    if !st.marked.is_empty() {
                        let files: Vec<PathBuf> = st.marked.iter().cloned().collect();
                        pending_action = Some(Action::Attach(files));
                        keep = false;
                    } else if let Some(direct) = st.try_direct_path() {
                        pending_action = Some(Action::Attach(vec![direct]));
                        keep = false;
                    } else if let Some((_, path, is_dir, _)) = st.entries.get(st.selected).cloned()
                    {
                        if is_dir {
                            st.dir = path;
                            st.filter.clear();
                            st.selected = 0;
                            st.reload();
                        } else {
                            pending_action = Some(Action::Attach(vec![path]));
                            keep = false;
                        }
                    }
                }
                KeyCode::Backspace => {
                    if st.filter.is_empty() {
                        if let Some(parent) = st.dir.parent().map(|p| p.to_path_buf()) {
                            st.dir = parent;
                            st.selected = 0;
                            st.reload();
                        }
                    } else {
                        st.filter.pop();
                        st.selected = 0;
                        st.reload();
                    }
                }
                KeyCode::Char(c) if !ctrl => {
                    st.filter.push(c);
                    st.selected = 0;
                    st.reload();
                }
                _ => {}
            },

            Overlay::ConfirmDelete(st) => match key.code {
                KeyCode::Esc | KeyCode::Char('n') | KeyCode::Char('N') => keep = false,
                KeyCode::Left | KeyCode::Right | KeyCode::Tab => {
                    st.delete_focused = !st.delete_focused;
                }
                KeyCode::Char('y') | KeyCode::Char('Y') => {
                    pending_action = Some(Action::ConfirmDelete(st.cid.clone()));
                    keep = false;
                }
                KeyCode::Enter => {
                    if st.delete_focused {
                        pending_action = Some(Action::ConfirmDelete(st.cid.clone()));
                    }
                    keep = false;
                }
                _ => {}
            },

            Overlay::Rename(st) => match key.code {
                KeyCode::Esc => keep = false,
                KeyCode::Enter => {
                    let t = st.text.trim().to_string();
                    if !t.is_empty() {
                        pending_action = Some(Action::ConfirmRename(st.cid.clone(), t));
                    }
                    keep = false;
                }
                KeyCode::Backspace => {
                    st.text.pop();
                }
                KeyCode::Char(c) if !ctrl => {
                    st.text.push(c);
                }
                _ => {}
            },

            Overlay::Help(st) => match key.code {
                KeyCode::Esc | KeyCode::Char('?') | KeyCode::Char('q') | KeyCode::F(1) => {
                    keep = false
                }
                KeyCode::Char('j') | KeyCode::Down => st.scroll = st.scroll.saturating_add(1),
                KeyCode::Char('k') | KeyCode::Up => st.scroll = st.scroll.saturating_sub(1),
                KeyCode::PageDown => st.scroll = st.scroll.saturating_add(10),
                KeyCode::PageUp => st.scroll = st.scroll.saturating_sub(10),
                _ => {}
            },

            Overlay::Account => match key.code {
                KeyCode::Esc | KeyCode::Char('q') | KeyCode::Enter => keep = false,
                _ => {}
            },
        }

        if keep {
            self.overlay = Some(ov);
        }
        if let Some(action) = pending_action {
            self.update(action);
        }
    }

    // -------------------------------------------------------------------------
    // Pure Action Dispatcher
    // -------------------------------------------------------------------------

    pub fn update(&mut self, action: Action) {
        self.dirty = true;
        match action {
            Action::Back => {
                // Escalation order: overlay -> unqueue -> stop stream -> toggle focus
                if self.overlay.is_some() {
                    self.overlay = None;
                } else if self.queued_prompt.is_some() {
                    self.return_queued_to_composer();
                } else if self.stream.is_some() {
                    self.stop_active_stream();
                } else {
                    self.focus = match self.focus {
                        Focus::Composer => {
                            self.transcript.ensure_cursor_on_focus();
                            Focus::Transcript
                        }
                        Focus::Transcript | Focus::Sidebar => Focus::Composer,
                    };
                }
            }

            Action::Interrupt => {
                // Ctrl+C order: stop stream + unqueue -> clear composer -> arm/quit
                if self.stream.is_some() || self.queued_prompt.is_some() {
                    self.stop_active_stream();
                    self.return_queued_to_composer();
                } else if !self.composer.is_empty() {
                    self.composer.clear();
                    self.set_toast(Toast::info("Cleared composer (^_ to undo)"));
                } else if matches!(self.quit, QuitState::ArmedAt(_)) {
                    self.quit = QuitState::Now;
                } else {
                    self.quit = QuitState::ArmedAt(Instant::now());
                }
            }

            Action::Quit => {
                self.quit = QuitState::Now;
            }

            Action::Suspend => {
                self.host_op = Some(PendingHostOp::Suspend);
            }

            Action::Redraw => {
                self.host_op = Some(PendingHostOp::ForceRedraw);
            }

            Action::Reconnect => {
                self.start_connect();
            }

            Action::RefreshSession => {
                if self.client.is_some() {
                    self.spawn_cookie_refresh(true);
                } else {
                    self.start_connect();
                }
            }

            Action::Focus(f) => {
                self.focus = f;
                if f == Focus::Transcript {
                    self.transcript.ensure_cursor_on_focus();
                }
            }

            Action::FocusNext => {
                self.focus = match self.focus {
                    Focus::Composer => {
                        self.transcript.ensure_cursor_on_focus();
                        Focus::Transcript
                    }
                    Focus::Transcript => {
                        if self.layout.sidebar_visible {
                            Focus::Sidebar
                        } else {
                            Focus::Composer
                        }
                    }
                    Focus::Sidebar => Focus::Composer,
                };
            }

            Action::FocusPrev => {
                self.focus = match self.focus {
                    Focus::Composer => {
                        if self.layout.sidebar_visible {
                            Focus::Sidebar
                        } else {
                            self.transcript.ensure_cursor_on_focus();
                            Focus::Transcript
                        }
                    }
                    Focus::Transcript => Focus::Composer,
                    Focus::Sidebar => {
                        self.transcript.ensure_cursor_on_focus();
                        Focus::Transcript
                    }
                };
            }

            Action::ToggleSidebar => {
                if self.config.ui.sidebar == "never" {
                    self.config.ui.sidebar = "auto".into();
                }
                if self.sidebar_open && self.focus == Focus::Sidebar {
                    self.sidebar_open = false;
                    self.focus = Focus::Composer;
                } else {
                    self.sidebar_open = true;
                    self.focus = Focus::Sidebar;
                }
            }

            Action::ToggleMouse => {
                let next = !self.mouse_enabled;
                self.mouse_enabled = next;
                self.host_op = Some(PendingHostOp::SetMouse(next));
                self.set_toast(Toast::info(if next {
                    "Mouse capture enabled"
                } else {
                    "Mouse capture disabled (native selection active)"
                }));
            }

            Action::OpenOverlay(kind) => self.open_overlay(kind),
            Action::CloseOverlay => self.overlay = None,

            Action::Submit => self.handle_submit(),

            Action::NewChat => {
                self.stop_active_stream();
                self.spawn_temp_cleanup_if_needed();
                self.context = ConversationContext::default();
                self.title = None;
                self.composer.attachments.clear();
                self.queued_prompt = None;
                self.transcript.clear();
                if self.layout.sidebar_is_drawer {
                    self.sidebar_open = false;
                }
                self.focus = Focus::Composer;
                self.set_toast(Toast::info("New conversation"));
            }

            Action::OpenConversation(cid) => {
                self.stop_active_stream();
                self.spawn_temp_cleanup_if_needed();
                self.temporary = false;
                self.queued_prompt = None;
                self.context = ConversationContext {
                    cid: cid.clone(),
                    ..Default::default()
                };
                self.title = self
                    .sidebar
                    .conversations
                    .iter()
                    .find(|c| c.id == cid)
                    .map(|c| c.title.clone());
                self.transcript.clear();
                self.load_conversation(&cid);
                if self.layout.sidebar_is_drawer {
                    self.sidebar_open = false;
                }
                self.focus = Focus::Composer;
            }

            Action::StopStream => self.stop_active_stream(),
            Action::Unqueue => self.return_queued_to_composer(),

            Action::Retry(turn_id) => {
                if let Some(pos) = self.transcript.turns.iter().position(|t| t.id == turn_id) {
                    if let Some(user_turn) = self.transcript.turns[..pos]
                        .iter()
                        .rev()
                        .find(|t| t.role == crate::transcript::Role::User)
                    {
                        let prompt = user_turn.raw.clone();
                        self.start_turn(prompt, Vec::new());
                    }
                }
            }

            Action::SetModel {
                model_query,
                model_id,
                model_label,
                thinking,
                persist,
            } => {
                self.model_query = model_query.clone();
                self.resolved_model_id = model_id;
                self.resolved_model_label = model_label.clone();
                self.thinking = thinking;
                if persist {
                    self.config.default_model = model_query;
                    self.config.default_thinking = thinking;
                    match self.config.save() {
                        Ok(()) => self.set_toast(Toast::ok(format!(
                            "Model set to {model_label} (saved as default)"
                        ))),
                        Err(e) => self.set_toast(Toast::error(format!("Save config failed: {e}"))),
                    }
                } else {
                    self.set_toast(Toast::ok(format!("Model: {model_label}")));
                }
            }

            Action::SetGem(gem) => match gem {
                Some((id, name)) => {
                    self.gem_id = Some(id);
                    self.gem_name = Some(name.clone());
                    self.set_toast(Toast::ok(format!("Gem: {name}")));
                }
                None => {
                    self.gem_id = None;
                    self.gem_name = None;
                    self.set_toast(Toast::info("Cleared active Gem"));
                }
            },

            Action::ToggleTemp => {
                self.temporary = !self.temporary;
                self.set_toast(Toast::info(if self.temporary {
                    "Temporary chat enabled (deleted on exit)"
                } else {
                    "Temporary chat disabled"
                }));
            }

            Action::Attach(paths) => {
                let mut added = 0usize;
                for p in paths {
                    match self.composer.add_attachment(p) {
                        Ok(_) => added += 1,
                        Err(e) => self.set_toast(Toast::error(e)),
                    }
                }
                if added > 0 {
                    self.set_toast(Toast::ok(format!(
                        "Attached {added} file{}",
                        if added == 1 { "" } else { "s" }
                    )));
                }
            }

            Action::Detach(idx) => {
                if idx < self.composer.attachments.len() {
                    let removed = self.composer.attachments.remove(idx);
                    self.set_toast(Toast::info(format!("Removed {}", removed.name)));
                }
            }

            Action::ClearAttachments => {
                self.composer.attachments.clear();
                self.set_toast(Toast::info("Cleared attachments"));
            }

            Action::ExportActive(dest) => {
                if self.context.is_empty() {
                    self.set_toast(Toast::error("No active conversation to export"));
                } else if let Some(client) = self.client.clone() {
                    let cid = self.context.cid.clone();
                    let tx = self.tx.clone();
                    tokio::spawn(async move {
                        let res = match client.get_conversation(&cid, 100).await {
                            Ok(detail) => std::fs::write(&dest, detail.to_markdown())
                                .map_err(|e| e.to_string()),
                            Err(e) => Err(e.to_string()),
                        };
                        let _ = tx.send(AppEvent::OpDone {
                            op: Op::SaveImage(dest),
                            result: res,
                        });
                    });
                } else {
                    self.set_toast(Toast::warn("Still connecting…"));
                }
            }

            Action::StartRename(cid) => {
                let current = self
                    .sidebar
                    .conversations
                    .iter()
                    .find(|c| c.id == cid)
                    .map(|c| c.title.clone())
                    .or_else(|| self.title.clone())
                    .unwrap_or_default();
                self.overlay = Some(Overlay::Rename(RenameOverlayState {
                    cid,
                    text: sanitize_single_line(&current),
                }));
            }

            Action::ConfirmRename(cid, new_title) => {
                let Some(client) = self.client.clone() else {
                    self.set_toast(Toast::warn("Still connecting…"));
                    return;
                };
                let tx = self.tx.clone();
                tokio::spawn(async move {
                    let res = client
                        .rename_conversation(&cid, &new_title)
                        .await
                        .map_err(|e| e.to_string());
                    let _ = tx.send(AppEvent::OpDone {
                        op: Op::Rename(cid, new_title),
                        result: res,
                    });
                });
            }

            Action::TogglePin(cid) => {
                let Some(client) = self.client.clone() else {
                    self.set_toast(Toast::warn("Still connecting…"));
                    return;
                };
                let currently_pinned = self
                    .sidebar
                    .conversations
                    .iter()
                    .find(|c| c.id == cid)
                    .map(|c| c.pinned)
                    .unwrap_or(false);
                let next = !currently_pinned;
                let tx = self.tx.clone();
                tokio::spawn(async move {
                    let res = client
                        .pin_conversation(&cid, next)
                        .await
                        .map_err(|e| e.to_string());
                    let _ = tx.send(AppEvent::OpDone {
                        op: Op::Pin(cid, next),
                        result: res,
                    });
                });
            }

            Action::RequestDelete(cid) => {
                let title = self
                    .sidebar
                    .conversations
                    .iter()
                    .find(|c| c.id == cid)
                    .map(|c| c.title.clone())
                    .or_else(|| self.title.clone())
                    .unwrap_or_else(|| cid.clone());
                self.overlay = Some(Overlay::ConfirmDelete(ConfirmDeleteState {
                    cid,
                    title,
                    delete_focused: false, // Cancel focused by default!
                }));
            }

            Action::ConfirmDelete(cid) => {
                let Some(client) = self.client.clone() else {
                    self.set_toast(Toast::warn("Still connecting…"));
                    return;
                };
                let tx = self.tx.clone();
                tokio::spawn(async move {
                    let res = client
                        .delete_conversation(&cid)
                        .await
                        .map_err(|e| e.to_string());
                    let _ = tx.send(AppEvent::OpDone {
                        op: Op::Delete(cid),
                        result: res,
                    });
                });
            }

            Action::LoadMoreConversations => self.fetch_conversations(true),

            // Transcript navigation
            Action::Scroll(delta) => self.transcript.scroll_by(delta),
            Action::PageScroll(pages) => self.transcript.scroll_page(pages),
            Action::Top => self.transcript.scroll_top(),
            Action::Bottom => self.transcript.scroll_bottom(),
            Action::PrevTurn => self.transcript.move_block_cursor(-1, true),
            Action::NextTurn => self.transcript.move_block_cursor(1, true),
            Action::PrevBlock => self.transcript.move_block_cursor(-1, false),
            Action::NextBlock => self.transcript.move_block_cursor(1, false),
            Action::ToggleBlock => {
                self.transcript.toggle_focused_block();
            }
            Action::ToggleBlockById(id) => {
                self.transcript.toggle_block_by_id(id);
            }
            Action::ToggleAllThoughts => {
                let mode = self.transcript.toggle_all_thoughts();
                self.set_toast(Toast::info(match mode {
                    ThoughtsMode::Expanded => "Thoughts expanded",
                    ThoughtsMode::Collapsed => "Thoughts collapsed",
                    ThoughtsMode::Hidden => "Thoughts hidden",
                }));
            }

            Action::Copy(target) => match target {
                CopyTarget::FocusedBlock => {
                    if let Some((text, kind)) = self.transcript.extract_copy_focused_block() {
                        self.copy_with_toast(&text, kind);
                    } else if let Some(last) = self.transcript.last_assistant_reply() {
                        self.copy_with_toast(&last, "last reply");
                    } else {
                        self.set_toast(Toast::error("Nothing to copy"));
                    }
                }
                CopyTarget::FocusedTurn => {
                    if let Some(text) = self.transcript.extract_copy_focused_turn() {
                        self.copy_with_toast(&text, "turn");
                    } else {
                        self.set_toast(Toast::error("Nothing to copy"));
                    }
                }
                CopyTarget::LastCodeBlock => {
                    if let Some(code) = self.transcript.last_code_block() {
                        self.copy_with_toast(&code, "code block");
                    } else {
                        self.set_toast(Toast::error("No code block in conversation"));
                    }
                }
                CopyTarget::LastReply => {
                    if let Some(reply) = self.transcript.last_assistant_reply() {
                        self.copy_with_toast(&reply, "reply");
                    } else {
                        self.set_toast(Toast::error("No Gemini reply yet"));
                    }
                }
                CopyTarget::CodeBlockNumber(n) => {
                    if let Some(code) = self.transcript.code_block_by_number(n) {
                        self.copy_with_toast(&code, "code block");
                    } else {
                        self.set_toast(Toast::error(format!("Code block #{n} not found")));
                    }
                }
            },

            Action::OpenLink(idx) => {
                let url = self
                    .transcript
                    .focused_sources()
                    .and_then(|s| s.get(idx as usize).map(|w| w.url.clone()))
                    .or_else(|| {
                        self.transcript
                            .focused_images()
                            .and_then(|imgs| imgs.get(idx as usize).map(|i| i.url.clone()))
                    });
                if let Some(url) = url {
                    open_url_in_browser(&url);
                    self.set_toast(Toast::info("Opened link in browser"));
                } else {
                    self.set_toast(Toast::error("No link or image on focused turn"));
                }
            }

            Action::SaveImage { url, index } => {
                let dir = self
                    .save_images_dir
                    .clone()
                    .unwrap_or_else(|| PathBuf::from("."));
                let dest = dir.join(format!(
                    "gemini_{}_{}.png",
                    chrono::Utc::now().timestamp(),
                    index
                ));
                self.spawn_save_image(url, dest);
            }

            Action::EditPrompt(_) => {}
            Action::FindOpen => self.transcript.open_find(),
            Action::FindNext => self.transcript.find_step(1),
            Action::FindPrev => self.transcript.find_step(-1),
            Action::FindClose => self.transcript.close_find(),

            // Composer
            Action::Edit(op) => self.composer.apply(op),
            Action::HistoryPrev => self.composer.history_prev(),
            Action::HistoryNext => self.composer.history_next(),
            Action::Complete => {
                if let Some(name) = self.composer.accept_completion() {
                    self.set_toast(Toast::ok(format!("Attached {name}")));
                }
            }
            Action::OpenEditor => {
                self.host_op = Some(PendingHostOp::OpenEditor);
            }

            // Memories
            Action::CreateMemory(content) => {
                let Some(client) = self.client.clone() else {
                    self.set_toast(Toast::warn("Still connecting…"));
                    return;
                };
                let tx = self.tx.clone();
                tokio::spawn(async move {
                    let res = client
                        .create_memory(&content)
                        .await
                        .map(|_| ())
                        .map_err(|e| e.to_string());
                    let _ = tx.send(AppEvent::OpDone {
                        op: Op::CreateMemory,
                        result: res,
                    });
                });
            }
            Action::DeleteMemory(id) => {
                let Some(client) = self.client.clone() else {
                    self.set_toast(Toast::warn("Still connecting…"));
                    return;
                };
                let tx = self.tx.clone();
                tokio::spawn(async move {
                    let res = client
                        .delete_memory(&id)
                        .await
                        .map_err(|e| e.to_string());
                    let _ = tx.send(AppEvent::OpDone {
                        op: Op::DeleteMemory(id),
                        result: res,
                    });
                });
            }
        }
    }

    fn open_overlay(&mut self, kind: OverlayKind) {
        match kind {
            OverlayKind::Palette => {
                let active_cid = (!self.context.is_empty()).then_some(self.context.cid.as_str());
                self.overlay = Some(Overlay::Palette(PaletteState::build(
                    &self.sidebar.conversations,
                    &self.recent_palette_ids,
                    active_cid,
                )));
            }
            OverlayKind::Model => {
                let loading = self.models_catalog.is_none();
                if loading {
                    self.fetch_models();
                }
                self.overlay = Some(Overlay::Model(ModelOverlayState {
                    query: String::new(),
                    selected: 0,
                    thinking: self.thinking,
                    loading,
                }));
            }
            OverlayKind::Gem => {
                let loading = self.gems.is_empty();
                self.fetch_gems();
                self.overlay = Some(Overlay::Gem(GemOverlayState {
                    query: String::new(),
                    selected: 0,
                    loading,
                }));
            }
            OverlayKind::Search => {
                self.overlay = Some(Overlay::Search(SearchOverlayState {
                    query: String::new(),
                    selected: 0,
                    hits: Vec::new(),
                    loading: false,
                    last_edit: None,
                    pending_dispatch: false,
                    show_preview: false,
                    preview_cid: None,
                    preview_detail: None,
                }));
            }
            OverlayKind::Memories => {
                let loading = self.memories.is_empty();
                self.fetch_memories();
                self.overlay = Some(Overlay::Memories(MemoriesOverlayState {
                    query: String::new(),
                    selected: 0,
                    loading,
                    adding: false,
                    add_input: String::new(),
                    armed_delete_id: None,
                }));
            }
            OverlayKind::Attach => {
                let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
                self.overlay = Some(Overlay::Attach(AttachOverlayState::open(cwd)));
            }
            OverlayKind::Help => {
                self.overlay = Some(Overlay::Help(HelpOverlayState::default()));
            }
            OverlayKind::Account => {
                if self.account.is_none() {
                    self.fetch_account();
                }
                self.overlay = Some(Overlay::Account);
            }
            OverlayKind::Rename => {
                if !self.context.is_empty() {
                    let cid = self.context.cid.clone();
                    self.update(Action::StartRename(cid));
                }
            }
        }
    }

    fn open_search_with_query(&mut self, query: String) {
        self.overlay = Some(Overlay::Search(SearchOverlayState {
            query: query.clone(),
            selected: 0,
            hits: Vec::new(),
            loading: true,
            last_edit: None,
            pending_dispatch: false,
            show_preview: false,
            preview_cid: None,
            preview_detail: None,
        }));
        self.dispatch_search(query);
    }

    // -------------------------------------------------------------------------
    // Submit & Slash Commands
    // -------------------------------------------------------------------------

    fn handle_submit(&mut self) {
        let raw = self.composer.text();
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return;
        }

        // `//` sends a literal `/`
        let prompt = if let Some(stripped) = trimmed.strip_prefix("//") {
            format!("/{stripped}")
        } else if trimmed.starts_with('/') {
            self.composer.clear();
            self.handle_slash_command(trimmed);
            return;
        } else {
            raw
        };

        let hp = history_path().ok();
        self.composer.push_history(&prompt, hp.as_deref());
        self.composer.clear();

        if self.client.is_none() {
            if matches!(self.conn_state, ConnectionState::Failed(_)) {
                self.composer.set_text(&prompt);
                self.set_toast(Toast::error("Not connected — press ^R to reconnect"));
                return;
            }
            self.queued_prompt = Some(prompt);
            self.set_toast(Toast::info("Queued — will send as soon as connected"));
            return;
        }

        if self.stream.is_some() {
            self.queued_prompt = Some(prompt);
            self.set_toast(Toast::info("Follow-up queued (esc to unqueue)"));
            return;
        }

        let files: Vec<PathBuf> = self
            .composer
            .attachments
            .drain(..)
            .map(|c| c.path)
            .collect();
        self.start_turn(prompt, files);
    }

    fn handle_slash_command(&mut self, input: &str) {
        let mut parts = input.splitn(2, char::is_whitespace);
        let cmd = parts.next().unwrap_or("");
        let arg = parts.next().unwrap_or("").trim();

        match cmd {
            "/exit" | "/quit" | "/q" => self.update(Action::Quit),
            "/help" | "/?" => self.update(Action::OpenOverlay(OverlayKind::Help)),
            "/new" => self.update(Action::NewChat),
            "/model" => {
                if arg.is_empty() {
                    self.update(Action::OpenOverlay(OverlayKind::Model));
                } else if let Some(ref cat) = self.models_catalog {
                    if let Some((id, label)) = cat.resolve(Some(arg), self.thinking) {
                        self.update(Action::SetModel {
                            model_query: Some(arg.to_string()),
                            model_id: Some(id),
                            model_label: label,
                            thinking: self.thinking,
                            persist: false,
                        });
                    } else {
                        self.set_toast(Toast::error(format!("Unknown model '{arg}'")));
                    }
                } else {
                    self.update(Action::OpenOverlay(OverlayKind::Model));
                }
            }
            "/thinking" => {
                if arg.is_empty() {
                    self.update(Action::OpenOverlay(OverlayKind::Model));
                } else if arg.eq_ignore_ascii_case("off") || arg.eq_ignore_ascii_case("default") {
                    self.thinking = None;
                    if let Some(ref cat) = self.models_catalog {
                        if let Some((id, label)) = cat.resolve(self.model_query.as_deref(), None) {
                            self.resolved_model_id = Some(id);
                            self.resolved_model_label = label;
                        }
                    }
                    self.set_toast(Toast::ok("Thinking level reset to default"));
                } else if let Some(level) = ThinkingLevel::parse(arg) {
                    self.thinking = Some(level);
                    if let Some(ref cat) = self.models_catalog {
                        if let Some((id, label)) =
                            cat.resolve(self.model_query.as_deref(), Some(level))
                        {
                            self.resolved_model_id = Some(id);
                            self.resolved_model_label = label;
                        }
                    }
                    self.set_toast(Toast::ok(format!("Thinking: {level}")));
                } else {
                    self.set_toast(Toast::error("Use: low, medium, high, or off"));
                }
            }
            "/gem" => {
                if arg.is_empty() {
                    self.update(Action::OpenOverlay(OverlayKind::Gem));
                } else if arg.eq_ignore_ascii_case("off") || arg.eq_ignore_ascii_case("none") {
                    self.update(Action::SetGem(None));
                } else if let Some(g) = self
                    .gems
                    .iter()
                    .find(|g| g.name.to_ascii_lowercase().contains(&arg.to_ascii_lowercase()))
                    .cloned()
                {
                    self.update(Action::SetGem(Some((g.id, g.name))));
                } else {
                    self.update(Action::OpenOverlay(OverlayKind::Gem));
                }
            }
            "/attach" => {
                if arg.is_empty() {
                    self.update(Action::OpenOverlay(OverlayKind::Attach));
                } else {
                    self.update(Action::Attach(vec![expand_tilde(arg)]));
                }
            }
            "/attachments" => {
                if arg.eq_ignore_ascii_case("clear") {
                    self.update(Action::ClearAttachments);
                } else {
                    let count = self.composer.attachments.len();
                    self.set_toast(Toast::info(format!("{count} attachment(s) queued")));
                }
            }
            "/thoughts" => self.update(Action::ToggleAllThoughts),
            "/temp" => self.update(Action::ToggleTemp),
            "/search" => {
                if arg.is_empty() {
                    self.update(Action::OpenOverlay(OverlayKind::Search));
                } else {
                    self.open_search_with_query(arg.to_string());
                }
            }
            "/memories" => self.update(Action::OpenOverlay(OverlayKind::Memories)),
            "/copy" => {
                if arg.is_empty() {
                    self.update(Action::Copy(CopyTarget::LastReply));
                } else if arg.eq_ignore_ascii_case("code") {
                    self.update(Action::Copy(CopyTarget::LastCodeBlock));
                } else if let Ok(n) = arg.parse::<u16>() {
                    self.update(Action::Copy(CopyTarget::CodeBlockNumber(n)));
                } else {
                    self.set_toast(Toast::error("Usage: /copy [code|<number>]"));
                }
            }
            "/rename" => {
                if self.context.is_empty() {
                    self.set_toast(Toast::error("No active conversation yet"));
                } else if arg.is_empty() {
                    let cid = self.context.cid.clone();
                    self.update(Action::StartRename(cid));
                } else {
                    let cid = self.context.cid.clone();
                    self.update(Action::ConfirmRename(cid, arg.to_string()));
                }
            }
            "/pin" => {
                if self.context.is_empty() {
                    self.set_toast(Toast::error("No active conversation yet"));
                } else {
                    let cid = self.context.cid.clone();
                    self.update(Action::TogglePin(cid));
                }
            }
            "/delete" => {
                if self.context.is_empty() {
                    self.set_toast(Toast::error("No active conversation yet"));
                } else {
                    let cid = self.context.cid.clone();
                    self.update(Action::RequestDelete(cid));
                }
            }
            "/export" => {
                if arg.is_empty() {
                    self.set_toast(Toast::error("Usage: /export <path.md>"));
                } else {
                    self.update(Action::ExportActive(expand_tilde(arg)));
                }
            }
            "/mouse" => {
                let next = match arg.to_ascii_lowercase().as_str() {
                    "on" | "true" | "1" => true,
                    "off" | "false" | "0" => false,
                    _ => !self.mouse_enabled,
                };
                self.mouse_enabled = next;
                self.host_op = Some(PendingHostOp::SetMouse(next));
                self.set_toast(Toast::info(if next {
                    "Mouse capture on"
                } else {
                    "Mouse capture off"
                }));
            }
            "/theme" => {
                if arg.is_empty() {
                    let next = match self.theme.name {
                        "ansi" => "gemini",
                        "gemini" => "mono",
                        _ => "ansi",
                    };
                    self.theme = Theme::from_name(next);
                } else {
                    self.theme = Theme::from_name(arg);
                }
                self.set_toast(Toast::ok(format!("Theme: {}", self.theme.name)));
            }
            "/refresh" => self.update(Action::RefreshSession),
            "/reconnect" => self.update(Action::Reconnect),
            "/account" => self.update(Action::OpenOverlay(OverlayKind::Account)),
            _ => {
                let known = SLASH_COMMANDS.iter().any(|c| c.name == cmd);
                if !known {
                    self.set_toast(Toast::error(format!(
                        "Unknown command '{cmd}' — type /help or // for literal /"
                    )));
                }
            }
        }
    }

    fn start_turn(&mut self, prompt: String, files: Vec<PathBuf>) {
        let Some(mut client) = self.client.clone() else {
            self.queued_prompt = Some(prompt);
            self.set_toast(Toast::info("Queued — waiting for connection"));
            return;
        };

        let attach_meta: Vec<(String, Option<u64>)> = files
            .iter()
            .map(|p| {
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| p.display().to_string());
                let size = std::fs::metadata(p).ok().map(|m| m.len());
                (name, size)
            })
            .collect();

        self.transcript.push_user_turn(prompt.clone(), attach_meta);
        let turn_id = self
            .transcript
            .begin_assistant_turn(Some(self.resolved_model_label.clone()));
        self.transcript.scroll_bottom();

        let req = SendRequest {
            prompt,
            model_id: self.resolved_model_id.clone(),
            context: self.context.clone(),
            files,
            gem_id: self.gem_id.clone(),
            temporary: self.temporary,
        };

        let label = Some(self.resolved_model_label.clone());
        let tx = self.tx.clone();

        let handle = tokio::spawn(async move {
            match client.send_message(req, label).await {
                Ok(mut stream) => {
                    while let Some(item) = stream.next().await {
                        match item {
                            Ok(ev) => {
                                if tx.send(AppEvent::Stream { turn: turn_id, ev }).is_err() {
                                    break;
                                }
                            }
                            Err(e) => {
                                let _ = tx.send(AppEvent::StreamErr {
                                    turn: turn_id,
                                    err: e.to_string(),
                                });
                                break;
                            }
                        }
                    }
                }
                Err(e) => {
                    let _ = tx.send(AppEvent::StreamErr {
                        turn: turn_id,
                        err: e.to_string(),
                    });
                }
            }
        });

        self.stream = Some(StreamHandle {
            turn_id,
            abort: handle.abort_handle(),
            started: Instant::now(),
        });
    }

    fn stop_active_stream(&mut self) {
        if let Some(handle) = self.stream.take() {
            handle.abort.abort();
            self.transcript.stop_assistant_turn(handle.turn_id);
        }
    }

    fn return_queued_to_composer(&mut self) {
        if let Some(q) = self.queued_prompt.take() {
            self.composer.prepend_text(&q);
            self.set_toast(Toast::warn("Follow-up returned to composer"));
        }
    }

    fn copy_with_toast(&mut self, text: &str, label: &str) {
        match copy_to_clipboard(text) {
            Ok(_) => {
                let lines = text.lines().count().max(1);
                self.set_toast(Toast::ok(format!(
                    "Copied {label} ({lines} line{})",
                    if lines == 1 { "" } else { "s" }
                )));
            }
            Err(e) => self.set_toast(Toast::error(format!("Copy failed: {e}"))),
        }
    }

    fn spawn_save_image(&self, url: String, dest: PathBuf) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let res = client
                .download_image(&url, &dest)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(AppEvent::OpDone {
                op: Op::SaveImage(dest),
                result: res,
            });
        });
    }

    fn spawn_temp_cleanup_if_needed(&mut self) {
        if self.temporary && !self.context.is_empty() {
            if let Some(client) = self.client.clone() {
                let cid = self.context.cid.clone();
                tokio::spawn(async move {
                    let _ = client.delete_conversation(&cid).await;
                });
                self.temp_deleted = true;
            }
        }
    }

    fn persist_local_state(&self) {
        let state = LocalState {
            last_context: if self.temporary || self.context.is_empty() {
                LocalState::load().last_context
            } else {
                Some(self.context.clone())
            },
            last_title: if self.temporary || self.context.is_empty() {
                LocalState::load().last_title
            } else {
                self.title.clone()
            },
            cached_conversations: self.sidebar.conversations.iter().take(40).cloned().collect(),
        };
        let _ = state.save();
    }

    /// Clean shutdown executed BEFORE terminal restoration: deletes TEMP chats
    /// with a 3-second cap so failures don't hang exit.
    pub async fn shutdown(&mut self) -> ExitSummary {
        self.stop_active_stream();

        if self.temporary && !self.context.is_empty() {
            if let Some(client) = self.client.clone() {
                let cid = self.context.cid.clone();
                let res = tokio::time::timeout(
                    Duration::from_secs(3),
                    client.delete_conversation(&cid),
                )
                .await;
                if matches!(res, Ok(Ok(()))) {
                    self.temp_deleted = true;
                }
            }
        } else if !self.context.is_empty() {
            self.persist_local_state();
        }

        ExitSummary {
            conversation_id: if self.temporary || self.context.is_empty() {
                None
            } else {
                Some(self.context.cid.clone())
            },
            title: if self.temporary {
                None
            } else {
                self.title.clone()
            },
            temporary_deleted: self.temp_deleted,
        }
    }
}

/// Launch and run the full-screen `bard-cli` TUI event loop.
///
/// Enters the alternate screen immediately and connects to Gemini Web in the
/// background so frame 1 appears in milliseconds with clear loading feedback.
pub async fn run_tui(config: AppConfig, opts: TuiOptions) -> Result<ExitSummary> {
    let mut guard = TerminalGuard::enter(config.ui.mouse)?;
    let (tx, mut rx) = mpsc::unbounded_channel::<AppEvent>();

    let mut app = App::new(
        config,
        opts,
        tx,
        guard.keyboard_enhanced(),
        guard.mouse_enabled(),
    );

    let mut term_events = TermEventStream::new();
    let mut anim_tick = tokio::time::interval(Duration::from_millis(80));
    anim_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    // Periodic check (every 60s) to trigger Google RotateCookies heartbeat on schedule (~9 min)
    let mut keepalive_tick = tokio::time::interval(Duration::from_secs(60));
    keepalive_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    keepalive_tick.tick().await; // consume immediate first tick

    #[cfg(unix)]
    let mut sigterm =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();

    let mut next_frame = Instant::now();

    loop {
        if app.dirty && Instant::now() >= next_frame {
            guard.draw_synchronized(|f| render::render(&mut app, f))?;
            app.dirty = false;
            next_frame = Instant::now() + Duration::from_millis(16);
        }

        // Execute host-level terminal ops requested during update()
        if let Some(op) = app.host_op.take() {
            match op {
                PendingHostOp::Suspend => {
                    guard.suspend_to_shell()?;
                    app.dirty = true;
                }
                PendingHostOp::SetMouse(enabled) => {
                    let _ = guard.set_mouse(enabled);
                }
                PendingHostOp::ForceRedraw => {
                    guard.terminal_mut().clear()?;
                    app.dirty = true;
                }
                PendingHostOp::OpenEditor => {
                    let current_text = app.composer.text();
                    let edited = guard.with_suspended(|| edit_in_external_editor(&current_text))?;
                    match edited {
                        Ok(new_text) => {
                            app.composer.set_text(new_text.trim_end_matches('\n'));
                            app.set_toast(Toast::ok("Updated from $EDITOR"));
                        }
                        Err(e) => app.set_toast(Toast::error(format!("Editor failed: {e}"))),
                    }
                    app.dirty = true;
                }
            }
            continue;
        }

        if matches!(app.quit, QuitState::Now) {
            break;
        }

        let is_dirty = app.dirty;
        let is_anim = app.animating();
        let has_client = app.client.is_some();

        #[cfg(unix)]
        let sigterm_fut = async {
            if let Some(ref mut s) = sigterm {
                s.recv().await
            } else {
                std::future::pending().await
            }
        };
        #[cfg(not(unix))]
        let sigterm_fut = std::future::pending::<Option<()>>();

        tokio::select! {
            maybe_ev = term_events.next() => {
                match maybe_ev {
                    Some(Ok(ev)) => app.on_terminal(ev),
                    Some(Err(_)) => {}
                    None => break,
                }
            }
            Some(ev) = rx.recv() => {
                app.on_event(ev);
            }
            _ = tokio::time::sleep_until(tokio::time::Instant::from_std(next_frame)), if is_dirty => {}
            _ = anim_tick.tick(), if is_anim => {
                app.on_tick();
            }
            _ = keepalive_tick.tick(), if has_client => {
                if let Some(ref c) = app.client {
                    let interval = Duration::from_secs(c.rotation_interval_secs());
                    if app.last_cookie_refresh.elapsed() >= interval {
                        app.spawn_cookie_refresh(false);
                    }
                }
            }
            _ = sigterm_fut => {
                app.quit = QuitState::Now;
            }
        }

        // Coalesce any queued background stream events into the next frame
        while let Ok(ev) = rx.try_recv() {
            app.on_event(ev);
        }
    }

    let summary = app.shutdown().await;
    drop(guard);
    Ok(summary)
}

fn edit_in_external_editor(initial: &str) -> Result<String, String> {
    let editor = std::env::var("VISUAL")
        .or_else(|_| std::env::var("EDITOR"))
        .unwrap_or_else(|_| "vi".to_string());

    let path = std::env::temp_dir().join(format!("bard_prompt_{}.md", std::process::id()));
    std::fs::write(&path, initial).map_err(|e| e.to_string())?;

    let mut parts = editor.split_whitespace();
    let bin = parts.next().unwrap_or("vi");
    let args: Vec<&str> = parts.collect();

    let status = Command::new(bin)
        .args(&args)
        .arg(&path)
        .status()
        .map_err(|e| format!("{bin}: {e}"))?;

    let content = std::fs::read_to_string(&path).map_err(|e| e.to_string());
    let _ = std::fs::remove_file(&path);

    if !status.success() {
        return Err(format!("{bin} exited with {status}"));
    }
    content
}

fn open_url_in_browser(url: &str) {
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg(url).spawn();
    #[cfg(target_os = "linux")]
    let _ = Command::new("xdg-open").arg(url).spawn();
    #[cfg(target_os = "windows")]
    let _ = Command::new("cmd").args(["/C", "start", "", url]).spawn();
}
