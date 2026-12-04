use crate::action::{Action, CopyTarget, Focus, OverlayKind};
use crate::fuzzy::{
    expand_tilde, format_bytes_short, format_relative_time, fuzzy_match, sanitize_single_line,
    truncate_end,
};
use crate::keymap::{KeyContext, KEYBINDINGS};
use crate::layout::{overlay_rect_confirm, overlay_rect_picker, overlay_rect_wide};
use crate::theme::{Icons, Theme};
use bard_core::{
    AccountInfo, ConversationDetail, ConversationSummary, Gem, MemoryItem, ModelCatalog, SearchHit,
    ThinkingLevel,
};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap};
use ratatui::Frame;
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Instant;
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone)]
pub enum Overlay {
    Palette(PaletteState),
    Model(ModelOverlayState),
    Gem(GemOverlayState),
    Search(SearchOverlayState),
    Memories(MemoriesOverlayState),
    Attach(AttachOverlayState),
    ConfirmDelete(ConfirmDeleteState),
    Rename(RenameOverlayState),
    Help(HelpOverlayState),
    Account,
}

#[derive(Debug, Clone)]
pub struct PaletteEntry {
    pub id: String,
    pub label: String,
    pub shortcut: &'static str,
    pub action: Action,
}

#[derive(Debug, Clone)]
pub struct PaletteState {
    pub query: String,
    pub selected: usize,
    pub entries: Vec<PaletteEntry>,
}

impl PaletteState {
    pub fn build(
        conversations: &[ConversationSummary],
        recent_ids: &[String],
        active_cid: Option<&str>,
    ) -> Self {
        let mut entries = vec![
            PaletteEntry {
                id: "new_chat".into(),
                label: "New conversation".into(),
                shortcut: "^N",
                action: Action::NewChat,
            },
            PaletteEntry {
                id: "model".into(),
                label: "Switch model & thinking depth".into(),
                shortcut: "^T",
                action: Action::OpenOverlay(OverlayKind::Model),
            },
            PaletteEntry {
                id: "search".into(),
                label: "Search all conversations".into(),
                shortcut: "^F",
                action: Action::OpenOverlay(OverlayKind::Search),
            },
            PaletteEntry {
                id: "gem".into(),
                label: "Choose or clear Gem".into(),
                shortcut: "/gem",
                action: Action::OpenOverlay(OverlayKind::Gem),
            },
            PaletteEntry {
                id: "attach".into(),
                label: "Attach file or image".into(),
                shortcut: "@",
                action: Action::OpenOverlay(OverlayKind::Attach),
            },
            PaletteEntry {
                id: "memories".into(),
                label: "Manage saved memories".into(),
                shortcut: "/memories",
                action: Action::OpenOverlay(OverlayKind::Memories),
            },
            PaletteEntry {
                id: "toggle_thoughts".into(),
                label: "Toggle thinking traces".into(),
                shortcut: "t",
                action: Action::ToggleAllThoughts,
            },
            PaletteEntry {
                id: "toggle_temp".into(),
                label: "Toggle temporary chat mode".into(),
                shortcut: "/temp",
                action: Action::ToggleTemp,
            },
            PaletteEntry {
                id: "toggle_sidebar".into(),
                label: "Toggle conversations sidebar".into(),
                shortcut: "^B",
                action: Action::ToggleSidebar,
            },
            PaletteEntry {
                id: "copy_code".into(),
                label: "Copy last code block".into(),
                shortcut: "^Y",
                action: Action::Copy(CopyTarget::LastCodeBlock),
            },
            PaletteEntry {
                id: "copy_reply".into(),
                label: "Copy last Gemini reply".into(),
                shortcut: "/copy",
                action: Action::Copy(CopyTarget::LastReply),
            },
            PaletteEntry {
                id: "editor".into(),
                label: "Open composer in $EDITOR".into(),
                shortcut: "^G",
                action: Action::OpenEditor,
            },
            PaletteEntry {
                id: "toggle_mouse".into(),
                label: "Toggle mouse capture".into(),
                shortcut: "/mouse",
                action: Action::ToggleMouse,
            },
            PaletteEntry {
                id: "account".into(),
                label: "Account & storage quota".into(),
                shortcut: "/account",
                action: Action::OpenOverlay(OverlayKind::Account),
            },
            PaletteEntry {
                id: "help".into(),
                label: "Keyboard shortcuts help".into(),
                shortcut: "F1",
                action: Action::OpenOverlay(OverlayKind::Help),
            },
        ];

        if let Some(cid) = active_cid {
            entries.push(PaletteEntry {
                id: "rename_active".into(),
                label: "Rename active conversation".into(),
                shortcut: "/rename",
                action: Action::StartRename(cid.to_string()),
            });
            entries.push(PaletteEntry {
                id: "pin_active".into(),
                label: "Pin / unpin active conversation".into(),
                shortcut: "/pin",
                action: Action::TogglePin(cid.to_string()),
            });
            entries.push(PaletteEntry {
                id: "delete_active".into(),
                label: "Delete active conversation".into(),
                shortcut: "/delete",
                action: Action::RequestDelete(cid.to_string()),
            });
        }

        // Rank recently used commands higher
        entries.sort_by_key(|e| {
            recent_ids
                .iter()
                .position(|r| r == &e.id)
                .unwrap_or(usize::MAX)
        });

        // Append cached conversations as "Go to: <title>"
        for c in conversations.iter().take(40) {
            entries.push(PaletteEntry {
                id: format!("goto:{}", c.id),
                label: format!("Go to: {}", sanitize_single_line(&c.title)),
                shortcut: "",
                action: Action::OpenConversation(c.id.clone()),
            });
        }

        Self {
            query: String::new(),
            selected: 0,
            entries,
        }
    }

    pub fn filtered(&self) -> Vec<(usize, Vec<usize>)> {
        let mut matches: Vec<(i32, usize, Vec<usize>)> = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| {
                fuzzy_match(&self.query, &e.label).map(|m| (m.score, i, m.indices))
            })
            .collect();
        if !self.query.trim().is_empty() {
            matches.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        }
        matches.into_iter().map(|(_, i, idxs)| (i, idxs)).collect()
    }
}

#[derive(Debug, Clone)]
pub struct ModelOverlayState {
    pub query: String,
    pub selected: usize,
    pub thinking: Option<ThinkingLevel>,
    pub loading: bool,
}

#[derive(Debug, Clone)]
pub struct GemOverlayState {
    pub query: String,
    pub selected: usize,
    pub loading: bool,
}

#[derive(Debug, Clone)]
pub struct SearchOverlayState {
    pub query: String,
    pub selected: usize,
    pub hits: Vec<SearchHit>,
    pub loading: bool,
    pub last_edit: Option<Instant>,
    pub pending_dispatch: bool,
    pub show_preview: bool,
    pub preview_cid: Option<String>,
    pub preview_detail: Option<ConversationDetail>,
}

#[derive(Debug, Clone)]
pub struct MemoriesOverlayState {
    pub query: String,
    pub selected: usize,
    pub loading: bool,
    pub adding: bool,
    pub add_input: String,
    pub armed_delete_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AttachOverlayState {
    pub dir: PathBuf,
    pub filter: String,
    pub entries: Vec<(String, PathBuf, bool, Option<u64>)>,
    pub selected: usize,
    pub marked: HashSet<PathBuf>,
}

impl AttachOverlayState {
    pub fn open(initial_dir: PathBuf) -> Self {
        let mut st = Self {
            dir: initial_dir,
            filter: String::new(),
            entries: Vec::new(),
            selected: 0,
            marked: HashSet::new(),
        };
        st.reload();
        st
    }

    pub fn reload(&mut self) {
        let mut list = Vec::new();
        if let Some(parent) = self.dir.parent() {
            list.push(("../".to_string(), parent.to_path_buf(), true, None));
        }
        if let Ok(rd) = std::fs::read_dir(&self.dir) {
            let mut dirs_vec = Vec::new();
            let mut files_vec = Vec::new();
            for entry in rd.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with('.') && !self.filter.starts_with('.') {
                    continue;
                }
                if !self.filter.is_empty() && fuzzy_match(&self.filter, &name).is_none() {
                    continue;
                }
                let path = entry.path();
                let is_dir = path.is_dir();
                let size = if is_dir {
                    None
                } else {
                    entry.metadata().ok().map(|m| m.len())
                };
                if is_dir {
                    dirs_vec.push((format!("{name}/"), path, true, None));
                } else {
                    files_vec.push((name, path, false, size));
                }
            }
            dirs_vec.sort_by(|a, b| a.0.cmp(&b.0));
            files_vec.sort_by(|a, b| a.0.cmp(&b.0));
            list.extend(dirs_vec);
            list.extend(files_vec);
        }
        self.entries = list;
        if self.selected >= self.entries.len() {
            self.selected = self.entries.len().saturating_sub(1);
        }
    }

    pub fn try_direct_path(&self) -> Option<PathBuf> {
        let trimmed = self.filter.trim();
        if trimmed.is_empty() {
            return None;
        }
        let p = if trimmed.starts_with('/') || trimmed.starts_with('~') {
            expand_tilde(trimmed)
        } else {
            self.dir.join(trimmed)
        };
        if p.is_file() {
            Some(p)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone)]
pub struct ConfirmDeleteState {
    pub cid: String,
    pub title: String,
    /// `false` = Cancel focused (default safe choice), `true` = Delete focused.
    pub delete_focused: bool,
}

#[derive(Debug, Clone)]
pub struct RenameOverlayState {
    pub cid: String,
    pub text: String,
}

#[derive(Debug, Clone, Default)]
pub struct HelpOverlayState {
    pub scroll: u16,
}

/// Dim every cell in the background before rendering a floating overlay.
pub fn dim_backdrop(frame: &mut Frame, area: Rect) {
    let buf = frame.buffer_mut();
    for y in area.y..area.y.saturating_add(area.height) {
        for x in area.x..area.x.saturating_add(area.width) {
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_style(cell.style().add_modifier(Modifier::DIM));
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render_overlay(
    frame: &mut Frame,
    area: Rect,
    overlay: &Overlay,
    focus_before: Focus,
    models: Option<&ModelCatalog>,
    active_model_label: &str,
    gems: &[Gem],
    active_gem_id: Option<&str>,
    memories: &[MemoryItem],
    account: Option<&AccountInfo>,
    theme: &Theme,
    icons: &Icons,
    spinner_tick: u64,
) {
    dim_backdrop(frame, area);

    match overlay {
        Overlay::Palette(st) => render_palette(frame, area, st, theme, icons),
        Overlay::Model(st) => {
            render_model_picker(frame, area, st, models, active_model_label, theme, icons, spinner_tick)
        }
        Overlay::Gem(st) => render_gem_picker(frame, area, st, gems, active_gem_id, theme, icons, spinner_tick),
        Overlay::Search(st) => render_search(frame, area, st, theme, icons, spinner_tick),
        Overlay::Memories(st) => render_memories(frame, area, st, memories, theme, icons, spinner_tick),
        Overlay::Attach(st) => render_attach(frame, area, st, theme, icons),
        Overlay::ConfirmDelete(st) => render_confirm_delete(frame, area, st, theme),
        Overlay::Rename(st) => render_rename(frame, area, st, theme, icons),
        Overlay::Help(st) => render_help(frame, area, st, focus_before, theme),
        Overlay::Account => render_account(frame, area, account, theme, icons, spinner_tick),
    }
}

fn overlay_frame<'a>(title: &str, hints: &str, border_style: Style, theme: &Theme) -> Block<'a> {
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(border_style)
        .title(Span::styled(format!(" {title} "), border_style.add_modifier(Modifier::BOLD)))
        .title_bottom(Line::from(Span::styled(format!(" {hints} "), theme.muted)).right_aligned())
}

fn highlight_fuzzy_spans(
    text: &str,
    matched_indices: &[usize],
    base: Style,
    highlight: Style,
) -> Vec<Span<'static>> {
    if matched_indices.is_empty() {
        return vec![Span::styled(text.to_string(), base)];
    }
    let set: HashSet<usize> = matched_indices.iter().copied().collect();
    let mut spans = Vec::new();
    let mut buf = String::new();
    let mut cur_hl = false;
    for (i, ch) in text.chars().enumerate() {
        let is_hl = set.contains(&i);
        if i > 0 && is_hl != cur_hl {
            spans.push(Span::styled(
                std::mem::take(&mut buf),
                if cur_hl { highlight } else { base },
            ));
        }
        cur_hl = is_hl;
        buf.push(ch);
    }
    if !buf.is_empty() {
        spans.push(Span::styled(buf, if cur_hl { highlight } else { base }));
    }
    spans
}

fn render_query_row(
    frame: &mut Frame,
    inner: Rect,
    query: &str,
    placeholder: &str,
    theme: &Theme,
    icons: &Icons,
) -> Rect {
    if inner.height < 2 {
        return Rect::default();
    }
    let input_rect = Rect::new(inner.x, inner.y, inner.width, 1);
    let sep_rect = Rect::new(inner.x, inner.y + 1, inner.width, 1);

    let line = if query.is_empty() {
        Line::from(vec![
            Span::styled(format!(" {} ", icons.prompt), theme.accent),
            Span::styled(placeholder.to_string(), theme.muted),
        ])
    } else {
        Line::from(vec![
            Span::styled(format!(" {} ", icons.prompt), theme.accent),
            Span::styled(query.to_string(), theme.fg),
        ])
    };
    frame.render_widget(Paragraph::new(line), input_rect);
    let cx = input_rect.x + 3 + (query.width() as u16).min(input_rect.width.saturating_sub(4));
    frame.set_cursor_position((cx, input_rect.y));

    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            "─".repeat(sep_rect.width as usize),
            theme.muted,
        ))),
        sep_rect,
    );

    Rect::new(
        inner.x,
        inner.y + 2,
        inner.width,
        inner.height.saturating_sub(2),
    )
}

fn render_palette(
    frame: &mut Frame,
    area: Rect,
    st: &PaletteState,
    theme: &Theme,
    icons: &Icons,
) {
    let filtered = st.filtered();
    let rect = overlay_rect_picker(area, filtered.len().max(6));
    frame.render_widget(Clear, rect);

    let blk = overlay_frame("Commands", "⏎ run · esc close", theme.accent, theme);
    let inner = blk.inner(rect);
    frame.render_widget(blk, rect);

    let list_area = render_query_row(frame, inner, &st.query, "Type a command or chat…", theme, icons);
    if list_area.height == 0 {
        return;
    }

    let max_vis = list_area.height as usize;
    let scroll = st.selected.saturating_sub(max_vis.saturating_sub(1));
    let mut rows = Vec::new();
    for (pos, (entry_idx, idxs)) in filtered.iter().enumerate().skip(scroll).take(max_vis) {
        let entry = &st.entries[*entry_idx];
        let is_sel = pos == st.selected;
        let marker = if is_sel {
            Span::styled(icons.select_bar, theme.accent)
        } else {
            Span::raw(" ")
        };
        let sc = entry.shortcut;
        let label_budget = (list_area.width as usize)
            .saturating_sub(3 + sc.width() + 2)
            .max(8);
        let label = truncate_end(&entry.label, label_budget, icons.ellipsis);
        let base_style = if is_sel { theme.selected_row } else { theme.fg };
        let mut spans = vec![marker, Span::raw(" ")];
        spans.extend(highlight_fuzzy_spans(&label, idxs, base_style, theme.fuzzy_match));

        if !sc.is_empty() {
            let gap = (list_area.width as usize)
                .saturating_sub(2 + label.width() + sc.width() + 1);
            spans.push(Span::raw(" ".repeat(gap)));
            spans.push(Span::styled(sc, theme.status_key));
        }
        rows.push(Line::from(spans));
    }

    if rows.is_empty() {
        rows.push(Line::from(Span::styled("  No matching commands", theme.muted)));
    }
    frame.render_widget(Paragraph::new(rows), list_area);
}

#[allow(clippy::too_many_arguments)]
fn render_model_picker(
    frame: &mut Frame,
    area: Rect,
    st: &ModelOverlayState,
    catalog: Option<&ModelCatalog>,
    active_model_label: &str,
    theme: &Theme,
    icons: &Icons,
    spinner_tick: u64,
) {
    let models = catalog.map(|c| c.models.as_slice()).unwrap_or(&[]);
    let filtered: Vec<(usize, Vec<usize>)> = models
        .iter()
        .enumerate()
        .filter_map(|(i, m)| {
            let hay = format!("{} {} {}", m.label, m.name, m.description);
            fuzzy_match(&st.query, &hay).map(|fm| (i, fm.indices))
        })
        .collect();

    let rect = overlay_rect_picker(area, filtered.len().max(5) + 2);
    frame.render_widget(Clear, rect);

    let blk = overlay_frame(
        "Model & Thinking",
        "⏎ apply · ←/→ thinking · ^S save default · esc close",
        theme.accent,
        theme,
    );
    let inner = blk.inner(rect);
    frame.render_widget(blk, rect);

    let body = render_query_row(frame, inner, &st.query, "Filter models…", theme, icons);
    if body.height < 2 {
        return;
    }

    let list_h = body.height.saturating_sub(2);
    let list_area = Rect::new(body.x, body.y, body.width, list_h);
    let think_area = Rect::new(body.x, body.y + list_h + 1, body.width, 1);

    if st.loading && models.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                format!(" {} Fetching account models…", icons.spinner_frame(spinner_tick)),
                theme.muted,
            ))),
            list_area,
        );
        return;
    }

    let mut rows = Vec::new();
    let max_vis = list_area.height as usize;
    let scroll = st.selected.saturating_sub(max_vis.saturating_sub(1));
    let selected_model = filtered
        .get(st.selected)
        .and_then(|(idx, _)| models.get(*idx));

    for (pos, (m_idx, _)) in filtered.iter().enumerate().skip(scroll).take(max_vis) {
        let m = &models[*m_idx];
        let is_sel = pos == st.selected;
        let is_cur = active_model_label.starts_with(&m.label);
        let marker = if is_sel {
            Span::styled(icons.select_bar, theme.accent)
        } else if is_cur {
            Span::styled(icons.dot, theme.accent)
        } else {
            Span::raw(" ")
        };
        let label_style = if is_sel { theme.selected_row } else { theme.fg_bold };
        let desc_budget = (list_area.width as usize)
            .saturating_sub(4 + m.label.width() + 2)
            .max(6);
        let desc = truncate_end(&m.description, desc_budget, icons.ellipsis);

        let mut spans = vec![
            marker,
            Span::raw(" "),
            Span::styled(m.label.clone(), label_style),
        ];
        if !desc.is_empty() {
            spans.push(Span::raw("  "));
            spans.push(Span::styled(desc, theme.muted));
        }
        rows.push(Line::from(spans));
    }
    frame.render_widget(Paragraph::new(rows), list_area);

    // Thinking level selector row for the highlighted model
    let mut t_spans = vec![Span::styled(" Thinking: ", theme.muted_bold)];
    if let Some(m) = selected_model {
        if m.thinking_variants.is_empty() {
            t_spans.push(Span::styled("not configurable for this model", theme.muted));
        } else {
            t_spans.push(Span::styled("‹ ", theme.muted));
            let mut choices: Vec<(Option<ThinkingLevel>, &str)> = vec![(None, "default")];
            for v in &m.thinking_variants {
                choices.push((Some(v.level), v.level.as_str()));
            }
            for (i, (lvl, lbl)) in choices.iter().enumerate() {
                if i > 0 {
                    t_spans.push(Span::styled(" │ ", theme.muted));
                }
                if st.thinking == *lvl {
                    t_spans.push(Span::styled(format!("[{lbl}]"), theme.accent_bold));
                } else {
                    t_spans.push(Span::styled(*lbl, theme.muted));
                }
            }
            t_spans.push(Span::styled(" ›", theme.muted));
        }
    }
    frame.render_widget(Paragraph::new(Line::from(t_spans)), think_area);
}

#[allow(clippy::too_many_arguments)]
fn render_gem_picker(
    frame: &mut Frame,
    area: Rect,
    st: &GemOverlayState,
    gems: &[Gem],
    active_gem_id: Option<&str>,
    theme: &Theme,
    icons: &Icons,
    spinner_tick: u64,
) {
    let items = gem_picker_items(gems, &st.query);
    let rect = overlay_rect_picker(area, items.len().max(6));
    frame.render_widget(Clear, rect);

    let blk = overlay_frame("Gems", "⏎ activate · esc close", theme.gem_badge, theme);
    let inner = blk.inner(rect);
    frame.render_widget(blk, rect);

    let list_area = render_query_row(frame, inner, &st.query, "Filter Gems…", theme, icons);
    if list_area.height == 0 {
        return;
    }

    if st.loading && gems.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                format!(" {} Loading Gems…", icons.spinner_frame(spinner_tick)),
                theme.muted,
            ))),
            list_area,
        );
        return;
    }

    let max_vis = list_area.height as usize;
    let scroll = st.selected.saturating_sub(max_vis.saturating_sub(1));
    let mut rows = Vec::new();
    for (pos, entry) in items.iter().enumerate().skip(scroll).take(max_vis) {
        let is_sel = pos == st.selected;
        let marker = if is_sel {
            Span::styled(icons.select_bar, theme.accent)
        } else {
            Span::raw(" ")
        };
        match entry {
            None => {
                let style = if is_sel { theme.selected_row } else { theme.fg };
                rows.push(Line::from(vec![
                    marker,
                    Span::raw(" "),
                    Span::styled("None (clear active Gem)", style),
                ]));
            }
            Some(g) => {
                let is_active = active_gem_id == Some(g.id.as_str());
                let tag = if g.is_custom { "custom" } else { "system" };
                let style = if is_sel { theme.selected_row } else { theme.fg };
                let desc_w = (list_area.width as usize)
                    .saturating_sub(12 + g.name.width())
                    .max(6);
                let desc = truncate_end(&sanitize_single_line(&g.description), desc_w, icons.ellipsis);
                let mut spans = vec![
                    marker,
                    Span::raw(" "),
                    Span::styled(g.name.clone(), style),
                    Span::styled(format!(" [{tag}]"), theme.muted),
                ];
                if is_active {
                    spans.push(Span::styled(format!(" {}", icons.ok), theme.ok));
                }
                if !desc.is_empty() {
                    spans.push(Span::raw(" "));
                    spans.push(Span::styled(desc, theme.muted));
                }
                rows.push(Line::from(spans));
            }
        }
    }
    frame.render_widget(Paragraph::new(rows), list_area);
}

pub fn gem_picker_items<'a>(gems: &'a [Gem], query: &str) -> Vec<Option<&'a Gem>> {
    let mut out: Vec<Option<&'a Gem>> = Vec::new();
    if query.trim().is_empty() || fuzzy_match(query, "none clear").is_some() {
        out.push(None);
    }
    let mut custom: Vec<&Gem> = gems
        .iter()
        .filter(|g| g.is_custom && fuzzy_match(query, &format!("{} {}", g.name, g.description)).is_some())
        .collect();
    let mut system: Vec<&Gem> = gems
        .iter()
        .filter(|g| !g.is_custom && fuzzy_match(query, &format!("{} {}", g.name, g.description)).is_some())
        .collect();
    custom.sort_by(|a, b| a.name.cmp(&b.name));
    system.sort_by(|a, b| a.name.cmp(&b.name));
    for g in custom {
        out.push(Some(g));
    }
    for g in system {
        out.push(Some(g));
    }
    out
}

fn render_search(
    frame: &mut Frame,
    area: Rect,
    st: &SearchOverlayState,
    theme: &Theme,
    icons: &Icons,
    spinner_tick: u64,
) {
    let wide = area.width >= 100 && st.show_preview;
    let rect = if wide {
        overlay_rect_wide(area, 96, 0.7)
    } else {
        overlay_rect_picker(area, st.hits.len().max(8) * 2)
    };
    frame.render_widget(Clear, rect);

    let hint = if area.width >= 100 {
        "⏎ open · Tab preview · esc close"
    } else {
        "⏎ open · esc close"
    };
    let blk = overlay_frame("Search History", hint, theme.warn, theme);
    let inner = blk.inner(rect);
    frame.render_widget(blk, rect);

    let body = render_query_row(frame, inner, &st.query, "Search all Gemini chats…", theme, icons);
    if body.height == 0 {
        return;
    }

    let (list_area, preview_area) = if wide {
        let chunks = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(52), Constraint::Percentage(48)])
            .split(body);
        (chunks[0], Some(chunks[1]))
    } else {
        (body, None)
    };

    if st.loading {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                format!(" {} Searching…", icons.spinner_frame(spinner_tick)),
                theme.muted,
            ))),
            list_area,
        );
    } else if st.query.trim().is_empty() {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "  Type to search full-text across all Gemini Web conversations.",
                theme.muted,
            ))),
            list_area,
        );
    } else if st.hits.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled("  No matching conversations.", theme.muted))),
            list_area,
        );
    } else {
        let item_h = 2usize;
        let max_items = (list_area.height as usize / item_h).max(1);
        let scroll = st.selected.saturating_sub(max_items.saturating_sub(1));
        let mut lines = Vec::new();
        for (idx, hit) in st.hits.iter().enumerate().skip(scroll).take(max_items) {
            let is_sel = idx == st.selected;
            let marker = if is_sel {
                Span::styled(icons.select_bar, theme.accent)
            } else {
                Span::raw(" ")
            };
            let date = format_relative_time(hit.updated_at);
            let title_w = (list_area.width as usize)
                .saturating_sub(3 + date.width() + 2)
                .max(8);
            let title = truncate_end(&sanitize_single_line(&hit.title), title_w, icons.ellipsis);
            let gap = (list_area.width as usize).saturating_sub(2 + title.width() + date.width() + 1);
            lines.push(Line::from(vec![
                marker,
                Span::raw(" "),
                Span::styled(
                    title,
                    if is_sel {
                        theme.selected_row
                    } else {
                        theme.fg_bold
                    },
                ),
                Span::raw(" ".repeat(gap)),
                Span::styled(date, theme.muted),
            ]));

            let snip = hit
                .snippet
                .as_deref()
                .map(sanitize_single_line)
                .unwrap_or_default();
            let snip_cut = truncate_end(&snip, (list_area.width as usize).saturating_sub(4), icons.ellipsis);
            lines.push(Line::from(vec![
                Span::raw("  "),
                Span::styled(snip_cut, theme.muted),
            ]));
        }
        frame.render_widget(Paragraph::new(lines), list_area);
    }

    if let Some(pa) = preview_area {
        let pblk = Block::default()
            .borders(Borders::LEFT)
            .border_style(theme.muted);
        let pinner = pblk.inner(pa);
        frame.render_widget(pblk, pa);

        let mut plines = Vec::new();
        if let Some(ref detail) = st.preview_detail {
            for t in detail.turns.iter().take(4) {
                plines.push(Line::from(vec![
                    Span::styled(format!(" {} ", icons.user_bar), theme.accent),
                    Span::styled(
                        truncate_end(&sanitize_single_line(&t.user_prompt), pinner.width.saturating_sub(4) as usize, icons.ellipsis),
                        theme.fg_bold,
                    ),
                ]));
                plines.push(Line::from(vec![
                    Span::raw("   "),
                    Span::styled(
                        truncate_end(&sanitize_single_line(&t.assistant_text), (pinner.width.saturating_sub(4) as usize) * 2, icons.ellipsis),
                        theme.muted,
                    ),
                ]));
                plines.push(Line::from(""));
            }
        } else {
            plines.push(Line::from(Span::styled(
                " Press Tab to load preview…",
                theme.muted,
            )));
        }
        frame.render_widget(Paragraph::new(plines).wrap(Wrap { trim: true }), pinner);
    }
}

fn render_memories(
    frame: &mut Frame,
    area: Rect,
    st: &MemoriesOverlayState,
    memories: &[MemoryItem],
    theme: &Theme,
    icons: &Icons,
    spinner_tick: u64,
) {
    let filtered: Vec<&MemoryItem> = memories
        .iter()
        .filter(|m| st.query.trim().is_empty() || fuzzy_match(&st.query, &m.content).is_some())
        .collect();

    let rect = overlay_rect_picker(area, filtered.len().max(6) + 2);
    frame.render_widget(Clear, rect);

    let hints = if st.adding {
        "⏎ save memory · esc cancel"
    } else {
        "a add · dd delete · esc close"
    };
    let blk = overlay_frame("Saved Memories", hints, theme.brand_spark, theme);
    let inner = blk.inner(rect);
    frame.render_widget(blk, rect);

    let list_area = if st.adding {
        render_query_row(frame, inner, &st.add_input, "New memory to save…", theme, icons)
    } else {
        render_query_row(frame, inner, &st.query, "Filter memories…", theme, icons)
    };
    if list_area.height == 0 {
        return;
    }

    if st.loading && memories.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                format!(" {} Loading memories…", icons.spinner_frame(spinner_tick)),
                theme.muted,
            ))),
            list_area,
        );
        return;
    }

    if filtered.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                "  No saved memories. Press `a` to add one.",
                theme.muted,
            ))),
            list_area,
        );
        return;
    }

    let max_vis = list_area.height as usize;
    let scroll = st.selected.saturating_sub(max_vis.saturating_sub(1));
    let mut rows = Vec::new();
    for (pos, item) in filtered.iter().enumerate().skip(scroll).take(max_vis) {
        let is_sel = pos == st.selected;
        let is_armed = st.armed_delete_id.as_deref() == Some(item.id.as_str());
        let marker = if is_armed {
            Span::styled(icons.select_bar, theme.danger)
        } else if is_sel {
            Span::styled(icons.select_bar, theme.accent)
        } else {
            Span::raw(" ")
        };
        let suffix = if is_armed { "  [press d again to delete]" } else { "" };
        let budget = (list_area.width as usize)
            .saturating_sub(3 + suffix.width())
            .max(8);
        let text = truncate_end(&sanitize_single_line(&item.content), budget, icons.ellipsis);
        let style = if is_armed {
            theme.danger_bold
        } else if is_sel {
            theme.selected_row
        } else {
            theme.fg
        };
        rows.push(Line::from(vec![
            marker,
            Span::raw(" "),
            Span::styled(text, style),
            Span::styled(suffix, theme.danger),
        ]));
    }
    frame.render_widget(Paragraph::new(rows), list_area);
}

fn render_attach(
    frame: &mut Frame,
    area: Rect,
    st: &AttachOverlayState,
    theme: &Theme,
    icons: &Icons,
) {
    let rect = overlay_rect_picker(area, st.entries.len().max(8));
    frame.render_widget(Clear, rect);

    let title = format!(
        "Attach ({})",
        truncate_end(&st.dir.display().to_string(), 32, icons.ellipsis)
    );
    let blk = overlay_frame(
        &title,
        "Space mark · ⏎ open/attach · esc close",
        theme.accent,
        theme,
    );
    let inner = blk.inner(rect);
    frame.render_widget(blk, rect);

    let list_area = render_query_row(frame, inner, &st.filter, "Filter or type file path…", theme, icons);
    if list_area.height == 0 {
        return;
    }

    let max_vis = list_area.height as usize;
    let scroll = st.selected.saturating_sub(max_vis.saturating_sub(1));
    let mut rows = Vec::new();
    for (pos, (name, path, is_dir, size)) in st.entries.iter().enumerate().skip(scroll).take(max_vis) {
        let is_sel = pos == st.selected;
        let is_marked = st.marked.contains(path);
        let marker = if is_sel {
            Span::styled(icons.select_bar, theme.accent)
        } else {
            Span::raw(" ")
        };
        let check = if *is_dir {
            "  "
        } else if is_marked {
            "✓ "
        } else {
            "· "
        };
        let sz = size.map(format_bytes_short).unwrap_or_default();
        let budget = (list_area.width as usize)
            .saturating_sub(5 + sz.width() + 2)
            .max(8);
        let cut = truncate_end(name, budget, icons.ellipsis);
        let gap = (list_area.width as usize).saturating_sub(4 + cut.width() + sz.width() + 1);
        let style = if is_sel {
            theme.selected_row
        } else if *is_dir {
            theme.accent
        } else {
            theme.fg
        };
        rows.push(Line::from(vec![
            marker,
            Span::raw(" "),
            Span::styled(check, if is_marked { theme.ok } else { theme.muted }),
            Span::styled(cut, style),
            Span::raw(" ".repeat(gap)),
            Span::styled(sz, theme.muted),
        ]));
    }
    if rows.is_empty() {
        rows.push(Line::from(Span::styled("  Empty directory or no match", theme.muted)));
    }
    frame.render_widget(Paragraph::new(rows), list_area);
}

fn render_confirm_delete(frame: &mut Frame, area: Rect, st: &ConfirmDeleteState, theme: &Theme) {
    let rect = overlay_rect_confirm(area);
    frame.render_widget(Clear, rect);

    let blk = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(theme.danger)
        .title(Span::styled(" Delete conversation ", theme.danger_bold))
        .title_bottom(
            Line::from(Span::styled(" y delete · n/esc cancel ", theme.muted)).right_aligned(),
        );
    let inner = blk.inner(rect);
    frame.render_widget(blk, rect);

    let title = truncate_end(&sanitize_single_line(&st.title), inner.width.saturating_sub(4) as usize, "…");
    let cancel_style = if !st.delete_focused {
        theme.accent_bold
    } else {
        theme.muted
    };
    let delete_style = if st.delete_focused {
        theme.danger_bold
    } else {
        theme.muted
    };

    let lines = vec![
        Line::from(Span::styled(format!(" \"{title}\""), theme.fg_bold)),
        Line::from(Span::styled(
            " will be permanently deleted from Gemini history.",
            theme.muted,
        )),
        Line::from(""),
        Line::from(vec![
            Span::raw("   "),
            Span::styled(
                if !st.delete_focused { "[ Cancel ]" } else { "  Cancel  " },
                cancel_style,
            ),
            Span::raw("     "),
            Span::styled(
                if st.delete_focused { "[ Delete ]" } else { "  Delete  " },
                delete_style,
            ),
        ]),
    ];
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn render_rename(
    frame: &mut Frame,
    area: Rect,
    st: &RenameOverlayState,
    theme: &Theme,
    icons: &Icons,
) {
    let w = 56u16.min(area.width.saturating_sub(4));
    let x = area.x + (area.width.saturating_sub(w)) / 2;
    let y = area.y + 2.min(area.height.saturating_sub(4));
    let rect = Rect::new(x, y, w, 3);
    frame.render_widget(Clear, rect);

    let blk = overlay_frame("Rename conversation", "⏎ save · esc cancel", theme.accent, theme);
    let inner = blk.inner(rect);
    frame.render_widget(blk, rect);

    let line = Line::from(vec![
        Span::styled(format!(" {} ", icons.prompt), theme.accent),
        Span::styled(st.text.clone(), theme.fg),
    ]);
    frame.render_widget(Paragraph::new(line), inner);
    let cx = inner.x + 3 + (st.text.width() as u16).min(inner.width.saturating_sub(4));
    frame.set_cursor_position((cx, inner.y));
}

fn render_help(
    frame: &mut Frame,
    area: Rect,
    st: &HelpOverlayState,
    focus_before: Focus,
    theme: &Theme,
) {
    let rect = overlay_rect_wide(area, 84, 0.80);
    frame.render_widget(Clear, rect);

    let blk = overlay_frame(
        "Keyboard Shortcuts",
        "j/k scroll · esc/? close",
        theme.accent,
        theme,
    );
    let inner = blk.inner(rect);
    frame.render_widget(blk, rect);

    let active_ctx = match focus_before {
        Focus::Composer => KeyContext::Composer,
        Focus::Transcript => KeyContext::Transcript,
        Focus::Sidebar => KeyContext::Sidebar,
    };

    let mut order = vec![active_ctx];
    for ctx in [
        KeyContext::Global,
        KeyContext::Composer,
        KeyContext::Transcript,
        KeyContext::Sidebar,
    ] {
        if !order.contains(&ctx) {
            order.push(ctx);
        }
    }

    let mut lines: Vec<Line<'static>> = Vec::new();
    for (ci, ctx) in order.iter().enumerate() {
        if ci > 0 {
            lines.push(Line::from(""));
        }
        let tag = if *ctx == active_ctx {
            format!(" {} (current focus)", ctx.title())
        } else {
            format!(" {}", ctx.title())
        };
        lines.push(Line::from(Span::styled(tag, theme.accent_bold)));

        for b in KEYBINDINGS.iter().filter(|b| b.context == *ctx) {
            lines.push(Line::from(vec![
                Span::raw("   "),
                Span::styled(format!("{:<12}", b.key), theme.status_key),
                Span::styled(b.description.to_string(), theme.muted),
            ]));
        }
    }

    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        " Tip: Hold Shift while dragging to select text natively, or run `/mouse off`.",
        theme.muted,
    )));

    frame.render_widget(Paragraph::new(lines).scroll((st.scroll, 0)), inner);
}

fn render_account(
    frame: &mut Frame,
    area: Rect,
    account: Option<&AccountInfo>,
    theme: &Theme,
    icons: &Icons,
    spinner_tick: u64,
) {
    let rect = overlay_rect_wide(area, 56, 0.35);
    frame.render_widget(Clear, rect);

    let blk = overlay_frame("Account", "esc close", theme.accent, theme);
    let inner = blk.inner(rect);
    frame.render_widget(blk, rect);

    let Some(info) = account else {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                format!(" {} Loading account info…", icons.spinner_frame(spinner_tick)),
                theme.muted,
            ))),
            inner,
        );
        return;
    };

    let mut lines = vec![
        Line::from(vec![
            Span::styled(" Email:   ", theme.muted),
            Span::styled(
                info.email.clone().unwrap_or_else(|| "unknown".into()),
                theme.fg_bold,
            ),
        ]),
        Line::from(vec![
            Span::styled(" Source:  ", theme.muted),
            Span::styled(
                format!("{} ({} cookies)", info.cookie_source, info.cookie_count),
                theme.fg,
            ),
        ]),
        Line::from(vec![
            Span::styled(" Build:   ", theme.muted),
            Span::styled(truncate_end(&info.build_label, 40, icons.ellipsis), theme.muted),
        ]),
    ];

    if let Some(ref q) = info.storage {
        let pct = if q.total_bytes > 0 {
            (q.used_bytes as f64 / q.total_bytes as f64).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let bar_w = 24usize;
        let filled = ((pct * bar_w as f64).round() as usize).min(bar_w);
        let bar = format!("{}{}", "█".repeat(filled), "░".repeat(bar_w - filled));
        lines.push(Line::from(""));
        lines.push(Line::from(vec![
            Span::styled(" Storage: ", theme.muted),
            Span::styled(
                format!(
                    "{} / {} ({:.0}%)",
                    format_bytes_short(q.used_bytes),
                    format_bytes_short(q.total_bytes),
                    pct * 100.0
                ),
                theme.fg,
            ),
        ]));
        lines.push(Line::from(vec![
            Span::raw("          "),
            Span::styled(bar, theme.accent),
        ]));
    }

    frame.render_widget(Paragraph::new(lines), inner);
}
