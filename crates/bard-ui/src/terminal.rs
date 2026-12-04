use crate::markdown::{render_markdown_full, StreamingMarkdown};
use crate::presenter::{Presenter, TurnHeader};
use bard_core::{
    AccountInfo, ConversationDetail, ConversationSummary, Gem, MemoryItem, ModelCatalog, SearchHit,
    TurnResult,
};
use chrono::{DateTime, Local, Utc};
use std::io::{self, Write};

const RESET: &str = "\x1b[0m";
const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[2m";
const ITALIC: &str = "\x1b[3m";
const CYAN: &str = "\x1b[36m";
const GREEN: &str = "\x1b[32m";
const YELLOW: &str = "\x1b[33m";
const RED: &str = "\x1b[31m";
const MAGENTA: &str = "\x1b[35m";
const BLUE: &str = "\x1b[34m";

pub struct TerminalPresenter {
    show_thoughts: bool,
    markdown: StreamingMarkdown,
    in_thoughts: bool,
    started_text: bool,
    waiting_shown: bool,
}

impl TerminalPresenter {
    pub fn new(show_thoughts: bool) -> Self {
        Self {
            show_thoughts,
            markdown: StreamingMarkdown::new(),
            in_thoughts: false,
            started_text: false,
            waiting_shown: false,
        }
    }

    fn clear_waiting(&mut self) {
        if self.waiting_shown {
            let mut err = io::stderr();
            let _ = write!(err, "\r\x1b[2K");
            let _ = err.flush();
            self.waiting_shown = false;
        }
    }
}

impl Presenter for TerminalPresenter {
    fn show_thoughts(&self) -> bool {
        self.show_thoughts
    }

    fn set_show_thoughts(&mut self, enabled: bool) {
        self.show_thoughts = enabled;
    }

    fn on_status(&mut self, message: &str) {
        let mut err = io::stderr();
        const SPINNER_CHARS: &[char] = &['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
        let has_spinner = message
            .chars()
            .next()
            .map(|c| SPINNER_CHARS.contains(&c))
            .unwrap_or(false);
        if has_spinner {
            let _ = write!(err, "\r\x1b[2K{DIM}{message}{RESET}");
        } else {
            let _ = write!(err, "\r\x1b[2K{DIM}⠋ {message}{RESET}");
        }
        let _ = err.flush();
        self.waiting_shown = true;
    }

    fn on_info(&mut self, message: &str) {
        self.clear_waiting();
        eprintln!("{CYAN}ℹ{RESET} {message}");
    }

    fn on_error(&mut self, message: &str) {
        self.clear_waiting();
        eprintln!("{RED}{BOLD}error:{RESET} {message}");
    }

    fn on_stream_start(&mut self, header: &TurnHeader) {
        self.markdown = StreamingMarkdown::new();
        self.in_thoughts = false;
        self.started_text = false;

        let mut tags = Vec::new();
        if let Some(ref m) = header.model_label {
            tags.push(m.clone());
        }
        if header.temporary {
            tags.push("temp".to_string());
        }
        if !header.attachment_names.is_empty() {
            tags.push(format!("📎 {}", header.attachment_names.join(", ")));
        }
        let label = if tags.is_empty() {
            "Thinking...".to_string()
        } else {
            format!("Thinking ({})...", tags.join(" • "))
        };
        self.on_status(&label);
    }

    fn on_thought_delta(&mut self, delta: &str) {
        if !self.show_thoughts {
            return;
        }
        self.clear_waiting();
        let mut out = io::stdout();
        if !self.in_thoughts {
            self.in_thoughts = true;
            let _ = writeln!(out, "{DIM}{ITALIC}── Thinking ──{RESET}");
        }
        let _ = write!(out, "{DIM}{ITALIC}{delta}{RESET}");
        let _ = out.flush();
    }

    fn on_text_delta(&mut self, delta: &str) {
        self.clear_waiting();
        let mut out = io::stdout();
        if self.in_thoughts && !self.started_text {
            let _ = writeln!(out, "\n{DIM}{ITALIC}──────────────{RESET}\n");
            self.in_thoughts = false;
        }
        self.started_text = true;
        self.markdown.push(delta, &mut out);
    }

    fn on_turn_complete(&mut self, result: &TurnResult) {
        self.clear_waiting();
        let mut out = io::stdout();
        if self.in_thoughts && !self.started_text {
            let _ = writeln!(out, "\n{DIM}{ITALIC}──────────────{RESET}\n");
            self.in_thoughts = false;
        }
        self.markdown.finish(&mut out);

        if !result.sources.is_empty() {
            let _ = writeln!(out, "{DIM}Sources:{RESET}");
            for (idx, src) in result.sources.iter().enumerate() {
                let _ = writeln!(
                    out,
                    "  {DIM}[{}]{RESET} \x1b]8;;{}\x1b\\{BLUE}{}{RESET}\x1b]8;;\x1b\\ {DIM}({}){RESET}",
                    idx + 1,
                    src.url,
                    src.title,
                    src.url
                );
            }
        }

        if !result.images.is_empty() {
            let _ = writeln!(out, "{DIM}Images:{RESET}");
            for (idx, img) in result.images.iter().enumerate() {
                let _ = writeln!(
                    out,
                    "  {DIM}[{}]{RESET} {} {DIM}({}){RESET}",
                    idx + 1,
                    img.title,
                    img.url
                );
            }
        }
        let _ = out.flush();
    }

    fn show_conversations(&mut self, items: &[ConversationSummary]) {
        self.clear_waiting();
        if items.is_empty() {
            println!("{DIM}No conversations found.{RESET}");
            return;
        }
        println!(
            "{BOLD}{:<20}  {:<16}  {}{RESET}",
            "ID", "UPDATED", "TITLE"
        );
        println!("{DIM}────────────────────────────────────────────────────────────────────────{RESET}");
        for item in items {
            let ts = item
                .updated_at
                .map(format_unix_ts)
                .unwrap_or_else(|| "-".to_string());
            let pin = if item.pinned { "📌 " } else { "" };
            println!(
                "{CYAN}{:<20}{RESET}  {DIM}{:<16}{RESET}  {pin}{}",
                item.id, ts, item.title
            );
        }
    }

    fn show_search_results(&mut self, query: &str, hits: &[SearchHit]) {
        self.clear_waiting();
        if hits.is_empty() {
            println!("{DIM}No conversations matching '{query}'.{RESET}");
            return;
        }
        println!("{BOLD}Search results for '{query}' ({}):{RESET}\n", hits.len());
        for hit in hits {
            let ts = hit
                .updated_at
                .map(format_unix_ts)
                .unwrap_or_else(|| "-".to_string());
            println!(
                "{CYAN}{}{RESET}  {BOLD}{}{RESET}  {DIM}{}{RESET}",
                hit.conversation_id, hit.title, ts
            );
            if let Some(ref snip) = hit.snippet {
                println!("  {DIM}{}{RESET}", snip.replace('\n', " "));
            }
        }
    }

    fn show_conversation(&mut self, detail: &ConversationDetail) {
        self.clear_waiting();
        let title = detail.title.as_deref().unwrap_or(&detail.id);
        println!("{BOLD}{MAGENTA}{title}{RESET} {DIM}({}){RESET}\n", detail.id);
        if detail.turns.is_empty() {
            println!("{DIM}(no messages){RESET}");
            return;
        }
        for turn in &detail.turns {
            println!("{BOLD}{GREEN}You:{RESET} {}", turn.user_prompt);
            println!();
            if self.show_thoughts {
                if let Some(ref thoughts) = turn.thoughts {
                    println!("{DIM}{ITALIC}── Thinking ──\n{thoughts}\n──────────────{RESET}\n");
                }
            }
            println!("{BOLD}{CYAN}Gemini:{RESET}");
            print!("{}", render_markdown_full(&turn.assistant_text));
            println!("{DIM}────────────────────────────────────────{RESET}");
        }
    }

    fn show_models(&mut self, catalog: &ModelCatalog) {
        self.clear_waiting();
        if catalog.models.is_empty() {
            println!("{DIM}No models discovered.{RESET}");
            return;
        }
        println!(
            "{BOLD}{:<18}  {:<14}  {:<24}  {}{RESET}",
            "ID", "MODEL", "DESCRIPTION", "THINKING"
        );
        println!("{DIM}────────────────────────────────────────────────────────────────────────────{RESET}");
        for m in &catalog.models {
            let def = if m.is_default {
                format!(" {GREEN}*{RESET}")
            } else {
                String::new()
            };
            let thinking = if m.thinking_variants.is_empty() {
                "-".to_string()
            } else {
                m.thinking_variants
                    .iter()
                    .map(|v| v.level.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            println!(
                "{DIM}{:<18}{RESET}  {CYAN}{:<14}{RESET}  {:<24}  {YELLOW}{}{RESET}{def}",
                m.id, m.label, m.description, thinking
            );
        }
        println!("\n{DIM}* account default — select with `-m <name|id>` and `-t low|medium|high`{RESET}");
    }

    fn show_gems(&mut self, gems: &[Gem]) {
        self.clear_waiting();
        if gems.is_empty() {
            println!("{DIM}No Gems found.{RESET}");
            return;
        }
        println!("{BOLD}{:<22}  {:<8}  {:<22}  {}{RESET}", "ID", "TYPE", "NAME", "DESCRIPTION");
        println!("{DIM}────────────────────────────────────────────────────────────────────────────────{RESET}");
        for g in gems {
            let kind = if g.is_custom { "custom" } else { "system" };
            let desc = truncate(&g.description.replace('\n', " "), 46);
            println!(
                "{DIM}{:<22}{RESET}  {YELLOW}{:<8}{RESET}  {CYAN}{:<22}{RESET}  {desc}",
                truncate(&g.id, 22),
                kind,
                truncate(&g.name, 22)
            );
        }
    }

    fn show_memories(&mut self, memories: &[MemoryItem]) {
        self.clear_waiting();
        if memories.is_empty() {
            println!("{DIM}No saved memories found. Add one with `bard-cli memories add \"...\"`.{RESET}");
            return;
        }
        println!("{BOLD}{:<28}  {}{RESET}", "ID", "MEMORY");
        println!("{DIM}────────────────────────────────────────────────────────────────────────{RESET}");
        for m in memories {
            println!("{DIM}{:<28}{RESET}  {}", m.id, m.content);
        }
    }

    fn show_account(&mut self, info: &AccountInfo) {
        self.clear_waiting();
        println!("{GREEN}{BOLD}Authenticated{RESET}");
        println!(
            "  {DIM}Account:{RESET}  {}",
            info.email.as_deref().unwrap_or("(unknown)")
        );
        if let Some(ref uid) = info.user_id {
            println!("  {DIM}User ID:{RESET}  {uid}");
        }
        println!(
            "  {DIM}Source:{RESET}   {} ({} cookies)",
            info.cookie_source, info.cookie_count
        );
        println!("  {DIM}Server:{RESET}   {}", info.build_label);
        if let Some(ref s) = info.storage {
            let pct = if s.total_bytes > 0 {
                (s.used_bytes as f64 / s.total_bytes as f64) * 100.0
            } else {
                0.0
            };
            println!(
                "  {DIM}Storage:{RESET}  {} / {} ({pct:.1}%)",
                human_bytes(s.used_bytes),
                human_bytes(s.total_bytes)
            );
        }
    }
}

fn format_unix_ts(secs: i64) -> String {
    DateTime::<Utc>::from_timestamp(secs, 0)
        .map(|dt| dt.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|| secs.to_string())
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut val = bytes as f64;
    let mut idx = 0;
    while val >= 1024.0 && idx < UNITS.len() - 1 {
        val /= 1024.0;
        idx += 1;
    }
    format!("{val:.1} {}", UNITS[idx])
}
