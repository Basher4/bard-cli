use crate::clipboard::{copy_to_clipboard, extract_last_code_block};
use crate::presenter::{Presenter, TurnHeader};
use anyhow::Result;
use bard_core::config::{history_path, LocalState};
use bard_core::{
    ConversationContext, GeminiClient, SendRequest, StreamEvent, ThinkingLevel, TurnResult,
};
use futures_util::StreamExt;
use rustyline::error::ReadlineError;
use rustyline::DefaultEditor;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const RESET: &str = "\x1b[0m";
const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[2m";
const CYAN: &str = "\x1b[36m";
const GREEN: &str = "\x1b[32m";
const YELLOW: &str = "\x1b[33m";

pub struct ReplOptions {
    pub initial_model: Option<String>,
    pub initial_thinking: Option<ThinkingLevel>,
    pub initial_context: ConversationContext,
    pub initial_title: Option<String>,
    pub initial_gem: Option<(String, String)>,
    pub temporary: bool,
    pub save_images_dir: Option<PathBuf>,
}

/// Lightweight scrolling REPL frontend decoupled from rendering via `Presenter`.
pub struct ReplFrontend {
    client: GeminiClient,
    presenter: Box<dyn Presenter>,
    model_query: Option<String>,
    thinking: Option<ThinkingLevel>,
    resolved_model_id: Option<String>,
    resolved_model_label: String,
    context: ConversationContext,
    title: Option<String>,
    gem_id: Option<String>,
    gem_name: Option<String>,
    temporary: bool,
    pending_files: Vec<PathBuf>,
    last_response: Option<String>,
    save_images_dir: Option<PathBuf>,
}

impl ReplFrontend {
    pub async fn new(
        mut client: GeminiClient,
        presenter: Box<dyn Presenter>,
        opts: ReplOptions,
    ) -> Result<Self> {
        let (resolved_id, resolved_label) = resolve_active_model(
            &mut client,
            opts.initial_model.as_deref(),
            opts.initial_thinking,
        )
        .await;

        let (gem_id, gem_name) = match opts.initial_gem {
            Some((id, name)) => (Some(id), Some(name)),
            None => (None, None),
        };

        Ok(Self {
            client,
            presenter,
            model_query: opts.initial_model,
            thinking: opts.initial_thinking,
            resolved_model_id: resolved_id,
            resolved_model_label: resolved_label,
            context: opts.initial_context,
            title: opts.initial_title,
            gem_id,
            gem_name,
            temporary: opts.temporary,
            pending_files: Vec::new(),
            last_response: None,
            save_images_dir: opts.save_images_dir,
        })
    }

    pub async fn run(&mut self) -> Result<()> {
        let mut rl = DefaultEditor::new()?;
        let hist = history_path().ok();
        if let Some(ref p) = hist {
            let _ = rl.load_history(p);
        }

        self.print_banner();

        loop {
            let prompt_str = self.format_prompt();
            match rl.readline(&prompt_str) {
                Ok(line) => {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }

                    // Multi-line continuation via trailing `\`
                    let full_input = if let Some(prefix) = line.strip_suffix('\\') {
                        let mut acc = prefix.to_string();
                        acc.push('\n');
                        loop {
                            match rl.readline("... ") {
                                Ok(next) => {
                                    if let Some(p) = next.strip_suffix('\\') {
                                        acc.push_str(p);
                                        acc.push('\n');
                                    } else {
                                        acc.push_str(&next);
                                        break;
                                    }
                                }
                                Err(_) => break,
                            }
                        }
                        acc
                    } else {
                        line
                    };

                    let _ = rl.add_history_entry(full_input.as_str());
                    let cmd = full_input.trim();

                    if cmd == "/ml" || cmd == "/multiline" {
                        if let Some(body) = read_multiline_block(&mut rl) {
                            if !body.trim().is_empty() {
                                self.send_turn(body).await;
                            }
                        }
                        continue;
                    }

                    if cmd.starts_with('/') {
                        if self.handle_slash_command(cmd).await {
                            break;
                        }
                        continue;
                    }

                    self.send_turn(full_input).await;
                }
                Err(ReadlineError::Interrupted) => {
                    println!("{DIM}(Ctrl-C — type /exit or press Ctrl-D to quit){RESET}");
                    continue;
                }
                Err(ReadlineError::Eof) => {
                    break;
                }
                Err(err) => {
                    self.presenter.on_error(&format!("input error: {err}"));
                    break;
                }
            }
        }

        self.cleanup_temp_if_needed().await;

        if let Some(ref p) = hist {
            if let Some(parent) = p.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = rl.save_history(p);
        }

        println!("{DIM}Goodbye.{RESET}");
        Ok(())
    }

    fn print_banner(&self) {
        let tokens = self.client.tokens();
        let email = tokens.email.as_deref().unwrap_or("logged in");
        println!(
            "{BOLD}{CYAN}bard-cli{RESET} {DIM}• {email} • model: {} • type /help for commands{RESET}",
            self.resolved_model_label
        );
        if !self.context.is_empty() {
            let label = self.title.as_deref().unwrap_or(&self.context.cid);
            println!("{DIM}Resuming conversation: {label} ({}){RESET}", self.context.cid);
        }
        if let Some(ref g) = self.gem_name {
            println!("{DIM}Active Gem: {g}{RESET}");
        }
        if self.temporary {
            println!("{YELLOW}Temporary mode enabled (chat will be deleted on /new or exit).{RESET}");
        }
        println!();
    }

    fn format_prompt(&self) -> String {
        let mut badges = vec![self.resolved_model_label.clone()];
        if let Some(ref g) = self.gem_name {
            badges.push(format!("gem:{g}"));
        }
        if self.temporary {
            badges.push("temp".to_string());
        }
        if !self.pending_files.is_empty() {
            badges.push(format!("📎{}", self.pending_files.len()));
        }
        format!("{GREEN}{BOLD}you{RESET} {DIM}[{}]{RESET} › ", badges.join(" • "))
    }

    async fn send_turn(&mut self, prompt: String) {
        let files = std::mem::take(&mut self.pending_files);
        let attachment_names: Vec<String> = files
            .iter()
            .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
            .collect();

        let header = TurnHeader {
            model_label: Some(self.resolved_model_label.clone()),
            temporary: self.temporary,
            attachment_names,
        };
        self.presenter.on_stream_start(&header);

        let req = SendRequest {
            prompt,
            model_id: self.resolved_model_id.clone(),
            context: self.context.clone(),
            files,
            gem_id: self.gem_id.clone(),
            temporary: self.temporary,
        };

        let started = Instant::now();
        let mut tick_idx: usize = 0;
        let mut tick = tokio::time::interval(Duration::from_millis(120));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let model_lbl = self.resolved_model_label.clone();

        let stream_res = {
            let send_fut = self
                .client
                .send_message(req, Some(self.resolved_model_label.clone()));
            tokio::pin!(send_fut);

            loop {
                tokio::select! {
                    res = &mut send_fut => break res,
                    _ = tick.tick() => {
                        tick_idx = tick_idx.wrapping_add(1);
                        self.presenter.on_status(&format_waiting_status(&model_lbl, "Thinking", started, tick_idx));
                    }
                    _ = tokio::signal::ctrl_c() => {
                        self.presenter.on_info("Cancelled.");
                        println!();
                        return;
                    }
                }
            }
        };

        let mut stream = match stream_res {
            Ok(s) => s,
            Err(e) => {
                self.presenter.on_error(&e.to_string());
                return;
            }
        };

        let mut final_result: Option<TurnResult> = None;
        let mut received_visible_output = false;
        let mut phase = "Thinking";
        loop {
            let next_item = tokio::select! {
                item = stream.next() => item,
                _ = tick.tick(), if !received_visible_output => {
                    tick_idx = tick_idx.wrapping_add(1);
                    self.presenter.on_status(&format_waiting_status(&model_lbl, phase, started, tick_idx));
                    continue;
                }
                _ = tokio::signal::ctrl_c() => {
                    self.presenter.on_info("Stopped.");
                    println!();
                    return;
                }
            };
            let Some(item) = next_item else {
                break;
            };
            match item {
                Ok(StreamEvent::Metadata { cid, rid, rcid }) => {
                    self.context = ConversationContext { cid, rid, rcid };
                }
                Ok(StreamEvent::ThoughtDelta { delta }) => {
                    phase = "Reasoning";
                    if self.presenter.show_thoughts() {
                        received_visible_output = true;
                    }
                    self.presenter.on_thought_delta(&delta);
                }
                Ok(StreamEvent::TextDelta { delta }) => {
                    received_visible_output = true;
                    self.presenter.on_text_delta(&delta);
                }
                Ok(StreamEvent::Done(res)) => {
                    received_visible_output = true;
                    self.presenter.on_turn_complete(&res);
                    final_result = Some(res);
                }
                Err(e) => {
                    self.presenter.on_error(&e.to_string());
                    return;
                }
            }
        }

        if let Some(res) = final_result {
            if !res.context.is_empty() {
                self.context = res.context.clone();
            }
            if res.title.is_some() {
                self.title = res.title.clone();
            }
            self.last_response = Some(res.text.clone());

            if !self.temporary && !self.context.is_empty() {
                let mut state = LocalState::load();
                state.last_context = Some(self.context.clone());
                state.last_title = self.title.clone();
                let _ = state.save();
            }

            if let Some(ref dir) = self.save_images_dir {
                for (idx, img) in res.images.iter().enumerate() {
                    let filename = format!("gemini_{}_{}.png", chrono::Utc::now().timestamp(), idx + 1);
                    let dest = dir.join(filename);
                    match self.client.download_image(&img.url, &dest).await {
                        Ok(()) => self
                            .presenter
                            .on_info(&format!("Saved image to {}", dest.display())),
                        Err(e) => self
                            .presenter
                            .on_error(&format!("Failed to save image: {e}")),
                    }
                }
            }
        }
        println!();
    }

    /// Returns `true` when the REPL should exit.
    async fn handle_slash_command(&mut self, input: &str) -> bool {
        let mut parts = input.splitn(2, char::is_whitespace);
        let cmd = parts.next().unwrap_or("");
        let arg = parts.next().unwrap_or("").trim();

        match cmd {
            "/exit" | "/quit" | "/q" => return true,
            "/help" | "/?" => {
                println!(
                    "{BOLD}Interactive Commands:{RESET}\n\
                     \x20 {CYAN}/new{RESET}                       Start a fresh conversation\n\
                     \x20 {CYAN}/model [name|id]{RESET}           List models or switch model\n\
                     \x20 {CYAN}/thinking [low|med|high|off]{RESET} Set thinking depth\n\
                     \x20 {CYAN}/attach <path>{RESET}             Attach file/image to next turn\n\
                     \x20 {CYAN}/attachments [clear]{RESET}       Show or clear queued attachments\n\
                     \x20 {CYAN}/thoughts{RESET}                  Toggle displaying model reasoning\n\
                     \x20 {CYAN}/temp{RESET}                      Toggle temporary (auto-delete) chat\n\
                     \x20 {CYAN}/gem [name|off]{RESET}            List Gems or activate/clear a Gem\n\
                     \x20 {CYAN}/copy [code]{RESET}               Copy last reply (or last code block)\n\
                     \x20 {CYAN}/rename <title>{RESET}            Rename active conversation\n\
                     \x20 {CYAN}/history{RESET}                   Show turns in current conversation\n\
                     \x20 {CYAN}/export <file.md>{RESET}          Export active conversation to Markdown\n\
                     \x20 {CYAN}/ml{RESET}                        Enter multi-line message (end with .)\n\
                     \x20 {CYAN}/exit{RESET}                      Quit REPL\n"
                );
            }
            "/new" => {
                self.cleanup_temp_if_needed().await;
                self.context = ConversationContext::default();
                self.title = None;
                self.pending_files.clear();
                self.presenter.on_info("Started a new conversation.");
            }
            "/model" => {
                if arg.is_empty() {
                    match self.client.list_models().await {
                        Ok(cat) => self.presenter.show_models(&cat),
                        Err(e) => self.presenter.on_error(&e.to_string()),
                    }
                } else {
                    match self.client.resolve_model(Some(arg), self.thinking).await {
                        Ok((id, label)) => {
                            self.model_query = Some(arg.to_string());
                            self.resolved_model_id = id;
                            self.resolved_model_label = label.unwrap_or_else(|| arg.to_string());
                            self.presenter.on_info(&format!(
                                "Switched model to {}",
                                self.resolved_model_label
                            ));
                        }
                        Err(e) => self.presenter.on_error(&e.to_string()),
                    }
                }
            }
            "/thinking" => {
                if arg.is_empty() {
                    let cur = self
                        .thinking
                        .map(|t| t.to_string())
                        .unwrap_or_else(|| "default".into());
                    self.presenter
                        .on_info(&format!("Current thinking level: {cur} (use low|medium|high|off)"));
                } else if arg.eq_ignore_ascii_case("off") || arg.eq_ignore_ascii_case("default") {
                    self.thinking = None;
                    let (id, label) = resolve_active_model(
                        &mut self.client,
                        self.model_query.as_deref(),
                        None,
                    )
                    .await;
                    self.resolved_model_id = id;
                    self.resolved_model_label = label;
                    self.presenter.on_info("Reset thinking level to default.");
                } else if let Some(level) = ThinkingLevel::parse(arg) {
                    self.thinking = Some(level);
                    let (id, label) = resolve_active_model(
                        &mut self.client,
                        self.model_query.as_deref(),
                        Some(level),
                    )
                    .await;
                    self.resolved_model_id = id;
                    self.resolved_model_label = label;
                    self.presenter.on_info(&format!(
                        "Set thinking level to {level} ({})",
                        self.resolved_model_label
                    ));
                } else {
                    self.presenter
                        .on_error("Invalid thinking level. Use: low, medium, high, or off");
                }
            }
            "/attach" => {
                if arg.is_empty() {
                    self.presenter.on_error("Usage: /attach <path>");
                } else {
                    let p = expand_tilde(arg);
                    if p.is_file() {
                        self.pending_files.push(p.clone());
                        self.presenter
                            .on_info(&format!("Attached {} (queued for next message)", p.display()));
                    } else {
                        self.presenter
                            .on_error(&format!("File not found: {}", p.display()));
                    }
                }
            }
            "/attachments" => {
                if arg.eq_ignore_ascii_case("clear") {
                    self.pending_files.clear();
                    self.presenter.on_info("Cleared queued attachments.");
                } else if self.pending_files.is_empty() {
                    self.presenter.on_info("No queued attachments.");
                } else {
                    for p in &self.pending_files {
                        println!("  📎 {}", p.display());
                    }
                }
            }
            "/thoughts" => {
                let next = !self.presenter.show_thoughts();
                self.presenter.set_show_thoughts(next);
                self.presenter.on_info(&format!(
                    "Show thoughts: {}",
                    if next { "on" } else { "off" }
                ));
            }
            "/temp" => {
                self.temporary = !self.temporary;
                self.presenter.on_info(&format!(
                    "Temporary mode: {}",
                    if self.temporary { "on" } else { "off" }
                ));
            }
            "/gem" => {
                if arg.is_empty() {
                    match self.client.list_gems().await {
                        Ok(gems) => self.presenter.show_gems(&gems),
                        Err(e) => self.presenter.on_error(&e.to_string()),
                    }
                } else if arg.eq_ignore_ascii_case("off") || arg.eq_ignore_ascii_case("none") {
                    self.gem_id = None;
                    self.gem_name = None;
                    self.presenter.on_info("Cleared active Gem.");
                } else {
                    match self.client.resolve_gem(arg).await {
                        Ok(gem) => {
                            self.gem_id = Some(gem.id);
                            self.gem_name = Some(gem.name.clone());
                            self.presenter
                                .on_info(&format!("Activated Gem: {}", gem.name));
                        }
                        Err(e) => self.presenter.on_error(&e.to_string()),
                    }
                }
            }
            "/copy" => {
                let Some(ref last) = self.last_response else {
                    self.presenter.on_error("No response yet to copy.");
                    return false;
                };
                let target = if arg.eq_ignore_ascii_case("code") {
                    match extract_last_code_block(last) {
                        Some(code) => code,
                        None => {
                            self.presenter.on_error("No fenced code block found in last response.");
                            return false;
                        }
                    }
                } else {
                    last.clone()
                };
                match copy_to_clipboard(&target) {
                    Ok(tool) => self
                        .presenter
                        .on_info(&format!("Copied {} chars to clipboard ({tool}).", target.len())),
                    Err(e) => self.presenter.on_error(&e.to_string()),
                }
            }
            "/rename" => {
                if self.context.is_empty() {
                    self.presenter.on_error("No active conversation yet.");
                } else if arg.is_empty() {
                    self.presenter.on_error("Usage: /rename <new title>");
                } else {
                    match self.client.rename_conversation(&self.context.cid, arg).await {
                        Ok(()) => {
                            self.title = Some(arg.to_string());
                            self.presenter
                                .on_info(&format!("Renamed conversation to '{arg}'."));
                        }
                        Err(e) => self.presenter.on_error(&e.to_string()),
                    }
                }
            }
            "/history" => {
                if self.context.is_empty() {
                    self.presenter.on_info("No turns in current conversation yet.");
                } else {
                    match self.client.get_conversation(&self.context.cid, 50).await {
                        Ok(detail) => self.presenter.show_conversation(&detail),
                        Err(e) => self.presenter.on_error(&e.to_string()),
                    }
                }
            }
            "/export" => {
                if self.context.is_empty() {
                    self.presenter.on_error("No active conversation to export.");
                } else if arg.is_empty() {
                    self.presenter.on_error("Usage: /export <path.md>");
                } else {
                    match self.client.get_conversation(&self.context.cid, 100).await {
                        Ok(detail) => {
                            let dest = expand_tilde(arg);
                            match std::fs::write(&dest, detail.to_markdown()) {
                                Ok(()) => self
                                    .presenter
                                    .on_info(&format!("Exported to {}", dest.display())),
                                Err(e) => self.presenter.on_error(&e.to_string()),
                            }
                        }
                        Err(e) => self.presenter.on_error(&e.to_string()),
                    }
                }
            }
            _ => {
                self.presenter
                    .on_error(&format!("Unknown command '{cmd}'. Type /help for commands."));
            }
        }
        false
    }

    async fn cleanup_temp_if_needed(&mut self) {
        if self.temporary && !self.context.is_empty() {
            let cid = self.context.cid.clone();
            if self.client.delete_conversation(&cid).await.is_ok() {
                self.presenter
                    .on_info(&format!("Deleted temporary conversation {cid}."));
            }
        }
    }
}

fn format_waiting_status(model: &str, phase: &str, started: Instant, tick_idx: usize) -> String {
    const SPIN: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
    let secs = started.elapsed().as_secs();
    let frame = SPIN[tick_idx % SPIN.len()];
    format!("{frame} {phase} ({model}) · {secs}s  [Ctrl-C to cancel]")
}

fn read_multiline_block(rl: &mut DefaultEditor) -> Option<String> {
    println!("{DIM}Multi-line mode: enter text, finish with `.` or `/end` on its own line.{RESET}");
    let mut lines = Vec::new();
    loop {
        match rl.readline("│ ") {
            Ok(line) => {
                let t = line.trim();
                if t == "." || t == "/end" {
                    return Some(lines.join("\n"));
                }
                lines.push(line);
            }
            Err(_) => return None,
        }
    }
}

fn expand_tilde(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(path)
}

async fn resolve_active_model(
    client: &mut GeminiClient,
    query: Option<&str>,
    thinking: Option<ThinkingLevel>,
) -> (Option<String>, String) {
    if let Ok((id, label)) = client.resolve_model(query, thinking).await {
        if id.is_some() {
            return (id, label.unwrap_or_else(|| "default".into()));
        }
    }
    if let Ok(cat) = client.list_models().await {
        if let Some(def) = cat.default_model() {
            return (Some(def.id.clone()), def.label.clone());
        }
    }
    (None, "default".to_string())
}
