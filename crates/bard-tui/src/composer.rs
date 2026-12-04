use crate::action::EditOp;
use crate::fuzzy::{expand_tilde, format_bytes_short, fuzzy_match, truncate_end};
use crate::layout::{ClickTarget, FrameLayout};
use crate::theme::{Icons, Theme};
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone)]
pub struct SlashCommandDef {
    pub name: &'static str,
    pub usage: &'static str,
    pub description: &'static str,
}

pub const SLASH_COMMANDS: &[SlashCommandDef] = &[
    SlashCommandDef { name: "/new", usage: "/new", description: "Start a fresh conversation" },
    SlashCommandDef { name: "/model", usage: "/model [name]", description: "Open model picker or switch model" },
    SlashCommandDef { name: "/thinking", usage: "/thinking [low|med|high|off]", description: "Set thinking depth" },
    SlashCommandDef { name: "/gem", usage: "/gem [name|off]", description: "Open Gem picker or activate/clear Gem" },
    SlashCommandDef { name: "/attach", usage: "/attach [path]", description: "Attach file/image or open picker" },
    SlashCommandDef { name: "/attachments", usage: "/attachments [clear]", description: "Show or clear queued attachments" },
    SlashCommandDef { name: "/thoughts", usage: "/thoughts", description: "Toggle displaying model reasoning" },
    SlashCommandDef { name: "/temp", usage: "/temp", description: "Toggle temporary (auto-delete) chat" },
    SlashCommandDef { name: "/search", usage: "/search [query]", description: "Server-side search across history" },
    SlashCommandDef { name: "/memories", usage: "/memories", description: "Manage Gemini saved memories" },
    SlashCommandDef { name: "/copy", usage: "/copy [code|N]", description: "Copy last reply, last code, or block #N" },
    SlashCommandDef { name: "/rename", usage: "/rename <title>", description: "Rename active conversation" },
    SlashCommandDef { name: "/pin", usage: "/pin", description: "Toggle pin on active conversation" },
    SlashCommandDef { name: "/delete", usage: "/delete", description: "Delete active conversation" },
    SlashCommandDef { name: "/export", usage: "/export <file.md>", description: "Export active conversation to Markdown" },
    SlashCommandDef { name: "/mouse", usage: "/mouse [on|off]", description: "Toggle mouse capture (for text selection)" },
    SlashCommandDef { name: "/theme", usage: "/theme [ansi|gemini|mono]", description: "Switch color theme" },
    SlashCommandDef { name: "/refresh", usage: "/refresh", description: "Rotate session cookies now" },
    SlashCommandDef { name: "/reconnect", usage: "/reconnect", description: "Reconnect or re-import browser session" },
    SlashCommandDef { name: "/account", usage: "/account", description: "Show account info and storage quota" },
    SlashCommandDef { name: "/help", usage: "/help", description: "Show keyboard shortcuts" },
    SlashCommandDef { name: "/exit", usage: "/exit", description: "Quit bard-cli" },
];

#[derive(Debug, Clone)]
pub struct AttachmentChip {
    pub path: PathBuf,
    pub name: String,
    pub size: Option<u64>,
}

impl AttachmentChip {
    pub fn from_path(path: PathBuf) -> Self {
        let name = path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| path.display().to_string());
        let size = std::fs::metadata(&path).ok().map(|m| m.len());
        Self { path, name, size }
    }
}

#[derive(Debug, Clone)]
pub struct PastedBlock {
    pub id: usize,
    pub line_count: usize,
    pub content: String,
}

#[derive(Debug, Clone)]
pub enum CompletionPopup {
    Slash {
        query: String,
        items: Vec<usize>, // indices into SLASH_COMMANDS
        selected: usize,
    },
    File {
        token_start_row: usize,
        token_start_col: usize,
        query: String,
        entries: Vec<(String, PathBuf, bool)>, // (display, full_path, is_dir)
        selected: usize,
    },
}

#[derive(Debug, Clone)]
struct UndoSnapshot {
    lines: Vec<String>,
    row: usize,
    col: usize,
}

pub struct Composer {
    pub lines: Vec<String>,
    pub row: usize,
    pub col: usize, // grapheme index in `lines[row]`
    pub attachments: Vec<AttachmentChip>,
    pub pasted_blocks: Vec<PastedBlock>,
    next_paste_id: usize,
    pub pending_drop_file: Option<PathBuf>,
    pub popup: Option<CompletionPopup>,
    pub history: Vec<String>,
    pub history_idx: Option<usize>,
    history_draft: Option<String>,
    undo_stack: Vec<UndoSnapshot>,
    last_edit_at: Option<Instant>,
    scroll_row: usize,
}

impl Default for Composer {
    fn default() -> Self {
        Self::new()
    }
}

impl Composer {
    pub fn new() -> Self {
        Self {
            lines: vec![String::new()],
            row: 0,
            col: 0,
            attachments: Vec::new(),
            pasted_blocks: Vec::new(),
            next_paste_id: 1,
            pending_drop_file: None,
            popup: None,
            history: Vec::new(),
            history_idx: None,
            history_draft: None,
            undo_stack: Vec::new(),
            last_edit_at: None,
            scroll_row: 0,
        }
    }

    pub fn load_history(&mut self, path: &Path) {
        if let Ok(content) = std::fs::read_to_string(path) {
            self.history = content
                .lines()
                .filter(|l| !l.trim().is_empty() && !l.starts_with("#V2"))
                .map(|l| l.replace("\\n", "\n"))
                .collect();
        }
    }

    pub fn push_history(&mut self, entry: &str, path: Option<&Path>) {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            return;
        }
        if self.history.last().map(|s| s.as_str()) != Some(trimmed) {
            self.history.push(trimmed.to_string());
            if self.history.len() > 500 {
                self.history.remove(0);
            }
            if let Some(p) = path {
                if let Some(parent) = p.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let encoded = self
                    .history
                    .iter()
                    .map(|h| h.replace('\n', "\\n"))
                    .collect::<Vec<_>>()
                    .join("\n");
                let _ = std::fs::write(p, format!("{encoded}\n"));
            }
        }
        self.history_idx = None;
        self.history_draft = None;
    }

    pub fn is_empty(&self) -> bool {
        self.lines.len() == 1 && self.lines[0].is_empty() && self.pasted_blocks.is_empty()
    }

    pub fn text(&self) -> String {
        let mut raw = self.lines.join("\n");
        for pb in &self.pasted_blocks {
            let token = format!("[Pasted #{} ({} lines)]", pb.id, pb.line_count);
            raw = raw.replace(&token, &pb.content);
        }
        raw
    }

    pub fn set_text(&mut self, text: &str) {
        self.save_undo(true);
        let clean = text.replace('\r', "");
        self.lines = clean.split('\n').map(|s| s.to_string()).collect();
        if self.lines.is_empty() {
            self.lines.push(String::new());
        }
        self.row = self.lines.len() - 1;
        self.col = grapheme_len(&self.lines[self.row]);
        self.pasted_blocks.clear();
        self.pending_drop_file = None;
        self.refresh_popup();
    }

    pub fn prepend_text(&mut self, prefix: &str) {
        let existing = self.text();
        if existing.trim().is_empty() {
            self.set_text(prefix);
        } else {
            self.set_text(&format!("{prefix}\n\n{existing}"));
        }
    }

    pub fn clear(&mut self) {
        if !self.is_empty() {
            self.save_undo(true);
        }
        self.lines = vec![String::new()];
        self.row = 0;
        self.col = 0;
        self.pasted_blocks.clear();
        self.pending_drop_file = None;
        self.popup = None;
        self.history_idx = None;
        self.history_draft = None;
        self.scroll_row = 0;
    }

    pub fn has_chips(&self, has_queued: bool) -> bool {
        !self.attachments.is_empty() || has_queued || self.pending_drop_file.is_some()
    }

    pub fn add_attachment(&mut self, path: PathBuf) -> Result<String, String> {
        let p = expand_tilde(&path.to_string_lossy());
        if !p.is_file() {
            return Err(format!("File not found: {}", p.display()));
        }
        let chip = AttachmentChip::from_path(p);
        let name = chip.name.clone();
        if !self.attachments.iter().any(|c| c.path == chip.path) {
            self.attachments.push(chip);
        }
        Ok(name)
    }

    pub fn handle_paste(&mut self, raw: &str) {
        let clean = raw.replace("\r\n", "\n").replace('\r', "\n");
        let trimmed = clean.trim();

        // Detect drag-and-drop single existing file path
        if !trimmed.contains('\n') && !trimmed.is_empty() {
            let unquoted = trimmed
                .trim_matches('\'')
                .trim_matches('"')
                .replace("\\ ", " ");
            let candidate = expand_tilde(&unquoted);
            if candidate.is_file() {
                self.pending_drop_file = Some(candidate);
                return;
            }
        }

        // Collapse large pastes (> 15 lines) into a placeholder token
        let line_count = clean.lines().count();
        if line_count > 15 {
            self.save_undo(true);
            let id = self.next_paste_id;
            self.next_paste_id += 1;
            let token = format!("[Pasted #{id} ({line_count} lines)]");
            self.pasted_blocks.push(PastedBlock {
                id,
                line_count,
                content: clean,
            });
            self.insert_str_raw(&token);
            self.refresh_popup();
            return;
        }

        self.save_undo(true);
        self.insert_str_raw(&clean);
        self.refresh_popup();
    }

    pub fn apply(&mut self, op: EditOp) {
        self.pending_drop_file = None;
        match op {
            EditOp::InsertChar(ch) => {
                let boundary = ch.is_whitespace();
                self.save_undo(boundary);
                let byte_idx = grapheme_to_byte(&self.lines[self.row], self.col);
                self.lines[self.row].insert(byte_idx, ch);
                self.col += 1;
                self.refresh_popup();
            }
            EditOp::InsertNewline => {
                self.save_undo(true);
                let byte_idx = grapheme_to_byte(&self.lines[self.row], self.col);
                let tail = self.lines[self.row].split_off(byte_idx);
                self.row += 1;
                self.lines.insert(self.row, tail);
                self.col = 0;
                self.refresh_popup();
            }
            EditOp::Backspace => {
                self.save_undo(false);
                if self.col > 0 {
                    let start = grapheme_to_byte(&self.lines[self.row], self.col - 1);
                    let end = grapheme_to_byte(&self.lines[self.row], self.col);
                    self.lines[self.row].replace_range(start..end, "");
                    self.col -= 1;
                } else if self.row > 0 {
                    let cur = self.lines.remove(self.row);
                    self.row -= 1;
                    self.col = grapheme_len(&self.lines[self.row]);
                    self.lines[self.row].push_str(&cur);
                }
                self.refresh_popup();
            }
            EditOp::Delete => {
                self.save_undo(false);
                let len = grapheme_len(&self.lines[self.row]);
                if self.col < len {
                    let start = grapheme_to_byte(&self.lines[self.row], self.col);
                    let end = grapheme_to_byte(&self.lines[self.row], self.col + 1);
                    self.lines[self.row].replace_range(start..end, "");
                } else if self.row + 1 < self.lines.len() {
                    let next = self.lines.remove(self.row + 1);
                    self.lines[self.row].push_str(&next);
                }
                self.refresh_popup();
            }
            EditOp::MoveLeft => {
                if self.col > 0 {
                    self.col -= 1;
                } else if self.row > 0 {
                    self.row -= 1;
                    self.col = grapheme_len(&self.lines[self.row]);
                }
            }
            EditOp::MoveRight => {
                let len = grapheme_len(&self.lines[self.row]);
                if self.col < len {
                    self.col += 1;
                } else if self.row + 1 < self.lines.len() {
                    self.row += 1;
                    self.col = 0;
                }
            }
            EditOp::MoveWordLeft => {
                let gs: Vec<&str> = self.lines[self.row].graphemes(true).collect();
                let mut c = self.col;
                while c > 0 && gs[c - 1].chars().all(|ch| ch.is_whitespace()) {
                    c -= 1;
                }
                while c > 0 && !gs[c - 1].chars().all(|ch| ch.is_whitespace()) {
                    c -= 1;
                }
                self.col = c;
            }
            EditOp::MoveWordRight => {
                let gs: Vec<&str> = self.lines[self.row].graphemes(true).collect();
                let mut c = self.col;
                while c < gs.len() && !gs[c].chars().all(|ch| ch.is_whitespace()) {
                    c += 1;
                }
                while c < gs.len() && gs[c].chars().all(|ch| ch.is_whitespace()) {
                    c += 1;
                }
                self.col = c;
            }
            EditOp::MoveUp => {
                if self.row > 0 {
                    self.row -= 1;
                    self.col = self.col.min(grapheme_len(&self.lines[self.row]));
                } else {
                    self.history_prev();
                }
            }
            EditOp::MoveDown => {
                if self.row + 1 < self.lines.len() {
                    self.row += 1;
                    self.col = self.col.min(grapheme_len(&self.lines[self.row]));
                } else {
                    self.history_next();
                }
            }
            EditOp::MoveLineStart => self.col = 0,
            EditOp::MoveLineEnd => self.col = grapheme_len(&self.lines[self.row]),
            EditOp::KillToLineEnd => {
                self.save_undo(true);
                let byte_idx = grapheme_to_byte(&self.lines[self.row], self.col);
                self.lines[self.row].truncate(byte_idx);
                self.refresh_popup();
            }
            EditOp::KillToLineStart => {
                self.save_undo(true);
                let byte_idx = grapheme_to_byte(&self.lines[self.row], self.col);
                self.lines[self.row].drain(..byte_idx);
                self.col = 0;
                self.refresh_popup();
            }
            EditOp::KillWordBack => {
                self.save_undo(true);
                let gs: Vec<&str> = self.lines[self.row].graphemes(true).collect();
                let mut c = self.col;
                while c > 0 && gs[c - 1].chars().all(|ch| ch.is_whitespace()) {
                    c -= 1;
                }
                while c > 0 && !gs[c - 1].chars().all(|ch| ch.is_whitespace()) {
                    c -= 1;
                }
                let start = grapheme_to_byte(&self.lines[self.row], c);
                let end = grapheme_to_byte(&self.lines[self.row], self.col);
                self.lines[self.row].replace_range(start..end, "");
                self.col = c;
                self.refresh_popup();
            }
            EditOp::Undo => {
                if let Some(snap) = self.undo_stack.pop() {
                    self.lines = snap.lines;
                    self.row = snap.row.min(self.lines.len().saturating_sub(1));
                    self.col = snap.col.min(grapheme_len(&self.lines[self.row]));
                    self.refresh_popup();
                }
            }
            EditOp::Clear => self.clear(),
        }
    }

    pub fn history_prev(&mut self) {
        if self.history.is_empty() {
            return;
        }
        let next_idx = match self.history_idx {
            None => {
                self.history_draft = Some(self.text());
                self.history.len() - 1
            }
            Some(0) => 0,
            Some(i) => i - 1,
        };
        self.history_idx = Some(next_idx);
        let item = self.history[next_idx].clone();
        self.set_text(&item);
        self.row = 0;
        self.col = grapheme_len(&self.lines[0]);
    }

    pub fn history_next(&mut self) {
        let Some(idx) = self.history_idx else {
            return;
        };
        if idx + 1 < self.history.len() {
            let next = idx + 1;
            self.history_idx = Some(next);
            let item = self.history[next].clone();
            self.set_text(&item);
        } else {
            self.history_idx = None;
            let draft = self.history_draft.take().unwrap_or_default();
            self.set_text(&draft);
        }
    }

    pub fn popup_move(&mut self, delta: i32) {
        match &mut self.popup {
            Some(CompletionPopup::Slash { items, selected, .. }) if !items.is_empty() => {
                let len = items.len() as i32;
                *selected = ((*selected as i32 + delta).rem_euclid(len)) as usize;
            }
            Some(CompletionPopup::File { entries, selected, .. }) if !entries.is_empty() => {
                let len = entries.len() as i32;
                *selected = ((*selected as i32 + delta).rem_euclid(len)) as usize;
            }
            _ => {}
        }
    }

    /// Accept the selected completion item. Returns `Some(attached_filename)` if a file was attached.
    pub fn accept_completion(&mut self) -> Option<String> {
        let popup = self.popup.take()?;
        match popup {
            CompletionPopup::Slash { items, selected, .. } => {
                if let Some(&cmd_idx) = items.get(selected) {
                    let name = SLASH_COMMANDS[cmd_idx].name;
                    self.lines = vec![format!("{name} ")];
                    self.row = 0;
                    self.col = grapheme_len(&self.lines[0]);
                }
                None
            }
            CompletionPopup::File {
                token_start_row,
                token_start_col,
                entries,
                selected,
                ..
            } => {
                let (display, path, is_dir) = entries.get(selected)?.clone();
                if is_dir {
                    // Replace `@...` with `@dir/` and continue completing inside the directory
                    if token_start_row == self.row {
                        let start_b = grapheme_to_byte(&self.lines[self.row], token_start_col);
                        let end_b = grapheme_to_byte(&self.lines[self.row], self.col);
                        let replacement = format!("@{display}");
                        self.lines[self.row].replace_range(start_b..end_b, &replacement);
                        self.col = token_start_col + grapheme_len(&replacement);
                        self.refresh_popup();
                    }
                    None
                } else {
                    // Remove the `@path` token from the composer and add an attachment chip
                    if token_start_row == self.row {
                        let start_b = grapheme_to_byte(&self.lines[self.row], token_start_col);
                        let end_b = grapheme_to_byte(&self.lines[self.row], self.col);
                        self.lines[self.row].replace_range(start_b..end_b, "");
                        self.col = token_start_col;
                    }
                    self.add_attachment(path).ok()
                }
            }
        }
    }

    fn refresh_popup(&mut self) {
        // 1. Slash command popup when composer starts with single `/` on line 0
        if self.lines.len() == 1 && self.row == 0 {
            let line = &self.lines[0];
            if line.starts_with('/') && !line.starts_with("//") && !line.contains(' ') {
                let q = &line[1..];
                let mut scored: Vec<(i32, usize)> = SLASH_COMMANDS
                    .iter()
                    .enumerate()
                    .filter_map(|(i, cmd)| {
                        fuzzy_match(q, &cmd.name[1..]).map(|m| (m.score, i))
                    })
                    .collect();
                scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
                let items: Vec<usize> = scored.into_iter().map(|(_, i)| i).collect();
                if !items.is_empty() {
                    self.popup = Some(CompletionPopup::Slash {
                        query: q.to_string(),
                        items,
                        selected: 0,
                    });
                    return;
                }
            }
        }

        // 2. `@path` inline file-path completion around the cursor
        let cur_line = &self.lines[self.row];
        let byte_pos = grapheme_to_byte(cur_line, self.col);
        let before = &cur_line[..byte_pos];
        if let Some(at_byte) = before.rfind('@') {
            let valid_boundary = at_byte == 0
                || before[..at_byte]
                    .chars()
                    .next_back()
                    .map(|c| c.is_whitespace())
                    .unwrap_or(true);
            let token = &before[at_byte + 1..];
            if valid_boundary && !token.contains(' ') {
                let entries = list_file_completions(token);
                if !entries.is_empty() {
                    let start_col = before[..at_byte].graphemes(true).count();
                    self.popup = Some(CompletionPopup::File {
                        token_start_row: self.row,
                        token_start_col: start_col,
                        query: token.to_string(),
                        entries,
                        selected: 0,
                    });
                    return;
                }
            }
        }

        self.popup = None;
    }

    fn insert_str_raw(&mut self, s: &str) {
        for ch in s.chars() {
            if ch == '\n' {
                let byte_idx = grapheme_to_byte(&self.lines[self.row], self.col);
                let tail = self.lines[self.row].split_off(byte_idx);
                self.row += 1;
                self.lines.insert(self.row, tail);
                self.col = 0;
            } else if !ch.is_control() || ch == '\t' {
                let byte_idx = grapheme_to_byte(&self.lines[self.row], self.col);
                if ch == '\t' {
                    self.lines[self.row].insert_str(byte_idx, "    ");
                    self.col += 4;
                } else {
                    self.lines[self.row].insert(byte_idx, ch);
                    self.col += 1;
                }
            }
        }
    }

    fn save_undo(&mut self, force: bool) {
        let now = Instant::now();
        let should_push = force
            || self
                .last_edit_at
                .map(|t| now.duration_since(t) > Duration::from_millis(500))
                .unwrap_or(true);
        if should_push {
            self.undo_stack.push(UndoSnapshot {
                lines: self.lines.clone(),
                row: self.row,
                col: self.col,
            });
            if self.undo_stack.len() > 100 {
                self.undo_stack.remove(0);
            }
        }
        self.last_edit_at = Some(now);
    }

    /// Compute soft-wrapped visual lines and cursor position for a given inner text width.
    pub fn visual_layout(&self, content_width: usize) -> (Vec<String>, usize, usize) {
        let w = content_width.max(8);
        let mut visual_lines = Vec::new();
        let mut cursor_vrow = 0;
        let mut cursor_vcol = 0;

        for (r_idx, line) in self.lines.iter().enumerate() {
            let gs: Vec<&str> = line.graphemes(true).collect();
            if gs.is_empty() {
                if r_idx == self.row {
                    cursor_vrow = visual_lines.len();
                    cursor_vcol = 0;
                }
                visual_lines.push(String::new());
                continue;
            }

            let mut cur = String::new();
            let mut cur_w = 0usize;
            for (g_idx, &g) in gs.iter().enumerate() {
                let gw = g.width();
                if cur_w > 0 && cur_w + gw > w {
                    visual_lines.push(std::mem::take(&mut cur));
                    cur_w = 0;
                }
                if r_idx == self.row && g_idx == self.col {
                    cursor_vrow = visual_lines.len();
                    cursor_vcol = cur_w;
                }
                cur.push_str(g);
                cur_w += gw;
            }
            if r_idx == self.row && self.col >= gs.len() {
                if cur_w >= w {
                    visual_lines.push(std::mem::take(&mut cur));
                    cursor_vrow = visual_lines.len();
                    cursor_vcol = 0;
                } else {
                    cursor_vrow = visual_lines.len();
                    cursor_vcol = cur_w;
                }
            }
            visual_lines.push(cur);
        }

        if visual_lines.is_empty() {
            visual_lines.push(String::new());
        }
        (visual_lines, cursor_vrow, cursor_vcol)
    }

    pub fn desired_rows(&self, area_width: u16) -> u16 {
        let content_w = (area_width as usize).saturating_sub(4).max(8);
        let (vlines, _, _) = self.visual_layout(content_w);
        (vlines.len() as u16).max(1)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        frame: &mut Frame,
        rule_area: Rect,
        chips_area: Rect,
        input_area: Rect,
        focused: bool,
        connecting: bool,
        streaming: bool,
        temporary: bool,
        model_label: &str,
        gem_name: Option<&str>,
        queued_prompt: Option<&str>,
        narrow: bool,
        theme: &Theme,
        icons: &Icons,
        layout: &mut FrameLayout,
    ) {
        // 1. Composer top rule with embedded right-aligned badges (or yellow TEMP rule)
        self.render_rule(
            frame,
            rule_area,
            focused,
            temporary,
            model_label,
            gem_name,
            narrow,
            theme,
            icons,
        );

        // 2. Chips row (attachments, queued prompt, drag-and-drop confirm)
        if chips_area.height > 0 {
            self.render_chips(frame, chips_area, queued_prompt, narrow, theme, icons, layout);
        }

        // 3. Multi-line soft-wrapped input with real IME cursor
        if input_area.height == 0 || input_area.width < 6 {
            return;
        }
        let left_margin = if narrow { 1usize } else { 2usize };
        let prompt_w = 2usize; // `› `
        let content_w = (input_area.width as usize)
            .saturating_sub(left_margin + prompt_w + 1)
            .max(8);

        let (vlines, cursor_vrow, cursor_vcol) = self.visual_layout(content_w);
        let max_vis = input_area.height as usize;

        if cursor_vrow < self.scroll_row {
            self.scroll_row = cursor_vrow;
        } else if cursor_vrow >= self.scroll_row + max_vis {
            self.scroll_row = cursor_vrow + 1 - max_vis;
        }

        let prompt_style = if focused {
            theme.prompt_focused
        } else {
            theme.muted
        };
        let pad = " ".repeat(left_margin);

        let mut render_lines: Vec<Line<'static>> = Vec::with_capacity(max_vis);
        if self.is_empty() {
            let placeholder = if connecting {
                if narrow {
                    "Connecting… type to queue"
                } else {
                    "Connecting… you can type now and press ⏎ to queue"
                }
            } else if streaming {
                "Type to queue a follow-up…"
            } else if narrow {
                "Ask Gemini…"
            } else {
                "Ask Gemini…  / commands · @ attach"
            };
            render_lines.push(Line::from(vec![
                Span::raw(pad.clone()),
                Span::styled(format!("{} ", icons.prompt), prompt_style),
                Span::styled(placeholder.to_string(), theme.muted),
            ]));
        } else {
            for (vi, text) in vlines
                .iter()
                .enumerate()
                .skip(self.scroll_row)
                .take(max_vis)
            {
                let pfx = if vi == 0 {
                    Span::styled(format!("{} ", icons.prompt), prompt_style)
                } else {
                    Span::raw("  ")
                };
                render_lines.push(Line::from(vec![
                    Span::raw(pad.clone()),
                    pfx,
                    Span::styled(text.clone(), theme.fg),
                ]));
            }
        }

        frame.render_widget(Paragraph::new(render_lines), input_area);

        // Place real terminal cursor for proper CJK/IME support
        if focused {
            let cy = input_area.y + (cursor_vrow.saturating_sub(self.scroll_row)) as u16;
            let cx = input_area.x + (left_margin + prompt_w + cursor_vcol) as u16;
            if cy < input_area.y + input_area.height && cx < input_area.x + input_area.width {
                frame.set_cursor_position((cx, cy));
            }
        }

        // 4. Completion popup anchored directly above composer rule
        if focused && self.popup.is_some() {
            self.render_popup(frame, rule_area, theme, icons);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_rule(
        &self,
        frame: &mut Frame,
        area: Rect,
        focused: bool,
        temporary: bool,
        model_label: &str,
        gem_name: Option<&str>,
        narrow: bool,
        theme: &Theme,
        icons: &Icons,
    ) {
        if area.width < 6 || area.height == 0 {
            return;
        }
        let rule_style = if temporary {
            theme.warn
        } else if focused {
            theme.accent
        } else {
            theme.muted
        };

        let left_badge = if temporary {
            if narrow {
                " TEMP ".to_string()
            } else {
                format!(" TEMP {} deleted on exit ", icons.dot)
            }
        } else {
            String::new()
        };

        // Build styled right-side badges: model (sky/cyan) + optional thinking (magenta) + optional gem (green)
        let mut right_spans: Vec<Span<'static>> = Vec::new();
        let mut right_w = 0usize;
        if !narrow {
            right_spans.push(Span::raw(" "));
            right_w += 1;

            if let Some(paren_pos) = model_label.find(" (") {
                let m_part = &model_label[..paren_pos];
                let t_part = &model_label[paren_pos..];
                right_spans.push(Span::styled(m_part.to_string(), theme.model_badge));
                right_spans.push(Span::styled(t_part.to_string(), theme.thinking_badge));
                right_w += model_label.width();
            } else {
                right_spans.push(Span::styled(model_label.to_string(), theme.model_badge));
                right_w += model_label.width();
            }

            if let Some(g) = gem_name {
                let sep = format!(" {} ", icons.dot);
                let gem_str = format!("{} {}", icons.gem, truncate_end(g, 16, icons.ellipsis));
                right_spans.push(Span::styled(sep.clone(), theme.muted));
                right_spans.push(Span::styled(gem_str.clone(), theme.gem_badge));
                right_w += sep.width() + gem_str.width();
            }

            right_spans.push(Span::raw(" "));
            right_w += 1;
        }

        let total = area.width as usize;
        let left_pad = 1usize;
        let right_tail = 2usize;
        let used = left_pad + left_badge.width() + right_w + right_tail;
        let mid_fill = total.saturating_sub(used);

        let mut spans = vec![Span::styled("─".repeat(left_pad), rule_style)];
        if !left_badge.is_empty() {
            spans.push(Span::styled(left_badge, theme.warn_bold));
        }
        spans.push(Span::styled("─".repeat(mid_fill), rule_style));
        spans.extend(right_spans);
        spans.push(Span::styled("─".repeat(right_tail.min(total)), rule_style));

        frame.render_widget(Paragraph::new(Line::from(spans)), area);
    }

    #[allow(clippy::too_many_arguments)]
    fn render_chips(
        &self,
        frame: &mut Frame,
        area: Rect,
        queued_prompt: Option<&str>,
        narrow: bool,
        theme: &Theme,
        icons: &Icons,
        layout: &mut FrameLayout,
    ) {
        if area.width < 10 || area.height == 0 {
            return;
        }
        let margin = if narrow { 1u16 } else { 2u16 };
        let mut spans = vec![Span::raw(" ".repeat(margin as usize))];
        let mut cur_x = area.x + margin;
        let max_x = area.x + area.width.saturating_sub(1);

        if let Some(ref drop_path) = self.pending_drop_file {
            let name = drop_path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| drop_path.display().to_string());
            spans.push(Span::styled(
                format!("Attach {name}? ⏎ confirm {} esc cancel", icons.dot),
                theme.accent_bold,
            ));
            frame.render_widget(Paragraph::new(Line::from(spans)), area);
            return;
        }

        if let Some(q) = queued_prompt {
            let preview = truncate_end(q.trim(), 28, icons.ellipsis);
            let txt = format!("[queued {} {preview}]", icons.dot);
            let w = txt.width() as u16;
            spans.push(Span::styled(txt, theme.warn));
            spans.push(Span::raw(" "));
            cur_x = cur_x.saturating_add(w + 1);
        }

        let total = self.attachments.len();
        for (idx, chip) in self.attachments.iter().enumerate() {
            let size_part = chip
                .size
                .map(|s| format!(" {} {}", icons.dot, format_bytes_short(s)))
                .unwrap_or_default();
            let name_short = truncate_end(&chip.name, 22, icons.ellipsis);
            let full_w = 1 + name_short.width() + size_part.width() + 2 + 1;
            let remaining_after = total.saturating_sub(idx + 1);
            let reserve = if remaining_after > 0 { 6 } else { 0 };

            if (cur_x as usize) + full_w + reserve > max_x as usize {
                let rest = total - idx;
                spans.push(Span::styled(format!("[+{rest}]"), theme.muted));
                break;
            }

            spans.push(Span::styled("[", theme.muted));
            spans.push(Span::styled(name_short, theme.chip_name));
            if !size_part.is_empty() {
                spans.push(Span::styled(size_part, theme.chip_size));
            }
            spans.push(Span::styled(format!(" {}]", icons.close), theme.muted));
            spans.push(Span::raw(" "));

            let chip_rect = Rect::new(cur_x, area.y, full_w as u16, 1);
            layout.push_hit(chip_rect, ClickTarget::RemoveChip(idx));
            cur_x = cur_x.saturating_add(full_w as u16 + 1);
        }

        frame.render_widget(Paragraph::new(Line::from(spans)), area);
    }

    fn render_popup(&self, frame: &mut Frame, anchor_rule: Rect, theme: &Theme, icons: &Icons) {
        let Some(ref popup) = self.popup else {
            return;
        };
        let (title, rows): (&str, Vec<Line<'static>>) = match popup {
            CompletionPopup::Slash { items, selected, .. } => {
                let visible: Vec<Line<'static>> = items
                    .iter()
                    .enumerate()
                    .take(8)
                    .map(|(i, &cmd_idx)| {
                        let cmd = &SLASH_COMMANDS[cmd_idx];
                        let is_sel = i == *selected;
                        let marker = if is_sel { icons.select_bar } else { " " };
                        let name_style = if is_sel {
                            theme.selected_row
                        } else {
                            theme.fg
                        };
                        Line::from(vec![
                            Span::styled(marker, theme.accent),
                            Span::styled(format!("{:<15}", cmd.name), name_style),
                            Span::styled(cmd.description.to_string(), theme.muted),
                        ])
                    })
                    .collect();
                (" Commands ", visible)
            }
            CompletionPopup::File { entries, selected, .. } => {
                let visible: Vec<Line<'static>> = entries
                    .iter()
                    .enumerate()
                    .take(8)
                    .map(|(i, (disp, _, is_dir))| {
                        let is_sel = i == *selected;
                        let marker = if is_sel { icons.select_bar } else { " " };
                        let style = if is_sel {
                            theme.selected_row
                        } else if *is_dir {
                            theme.accent
                        } else {
                            theme.fg
                        };
                        Line::from(vec![
                            Span::styled(marker, theme.accent),
                            Span::styled(disp.clone(), style),
                        ])
                    })
                    .collect();
                (" Attach file ", visible)
            }
        };

        if rows.is_empty() || anchor_rule.y < 4 {
            return;
        }

        let h = (rows.len() as u16 + 2).min(anchor_rule.y.saturating_sub(1));
        let w = anchor_rule.width.saturating_sub(4).clamp(28, 64);
        let x = anchor_rule.x + 2;
        let y = anchor_rule.y.saturating_sub(h);
        let rect = Rect::new(x, y, w, h);

        frame.render_widget(Clear, rect);
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(theme.accent)
            .title(Span::styled(title, theme.accent_bold));
        let inner = block.inner(rect);
        frame.render_widget(block, rect);
        frame.render_widget(Paragraph::new(rows), inner);
    }
}

fn grapheme_len(s: &str) -> usize {
    s.graphemes(true).count()
}

fn grapheme_to_byte(s: &str, col: usize) -> usize {
    s.grapheme_indices(true)
        .nth(col)
        .map(|(idx, _)| idx)
        .unwrap_or(s.len())
}

pub fn list_file_completions(raw_query: &str) -> Vec<(String, PathBuf, bool)> {
    let expanded = if raw_query.starts_with('~') {
        expand_tilde(raw_query).to_string_lossy().to_string()
    } else {
        raw_query.to_string()
    };

    let (dir_str, prefix) = match expanded.rfind('/') {
        Some(pos) => (&expanded[..=pos], &expanded[pos + 1..]),
        None => ("", expanded.as_str()),
    };

    let search_dir = if dir_str.is_empty() {
        PathBuf::from(".")
    } else {
        PathBuf::from(dir_str)
    };

    let Ok(rd) = std::fs::read_dir(&search_dir) else {
        return Vec::new();
    };

    let show_hidden = prefix.starts_with('.');
    let mut entries = Vec::new();
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        if !prefix.is_empty() && fuzzy_match(prefix, &name).is_none() {
            continue;
        }
        let path = entry.path();
        let is_dir = path.is_dir();
        let display = if is_dir {
            format!("{dir_str}{name}/")
        } else {
            format!("{dir_str}{name}")
        };
        entries.push((display, path, is_dir));
    }

    entries.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(&b.0)));
    entries.truncate(20);
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composer_multiline_and_undo() {
        let mut c = Composer::new();
        for ch in "hello world".chars() {
            c.apply(EditOp::InsertChar(ch));
        }
        c.apply(EditOp::InsertNewline);
        for ch in "line 2".chars() {
            c.apply(EditOp::InsertChar(ch));
        }
        assert_eq!(c.text(), "hello world\nline 2");
        c.apply(EditOp::Undo);
        assert_eq!(c.text(), "hello world\nline");
        c.apply(EditOp::Undo);
        assert_eq!(c.text(), "hello world");
    }

    #[test]
    fn composer_soft_wraps_and_tracks_cursor() {
        let mut c = Composer::new();
        c.set_text("abcdefghijklmno");
        let (vlines, row, col) = c.visual_layout(10);
        assert_eq!(vlines, vec!["abcdefghij", "klmno"]);
        assert_eq!((row, col), (1, 5));
    }
}
