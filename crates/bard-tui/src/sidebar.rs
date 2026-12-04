use crate::fuzzy::{format_bytes_short, format_relative_time, sanitize_single_line, truncate_end};
use crate::layout::{ClickTarget, FrameLayout};
use crate::theme::{Icons, Theme};
use bard_core::{ConversationSummary, StorageQuota};
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone)]
pub struct InlineRename {
    pub cid: String,
    pub text: String,
}

#[derive(Debug, Default)]
pub struct Sidebar {
    pub conversations: Vec<ConversationSummary>,
    pub next_page_token: Option<String>,
    pub loading: bool,
    pub loading_more: bool,
    pub selected: usize,
    pub scroll: usize,
    pub filter_active: bool,
    pub filter_query: String,
    pub inline_rename: Option<InlineRename>,
}

impl Sidebar {
    pub fn set_initial_cached(&mut self, items: Vec<ConversationSummary>) {
        if self.conversations.is_empty() {
            self.conversations = items;
        }
    }

    pub fn replace_page(&mut self, items: Vec<ConversationSummary>, next_token: Option<String>) {
        self.conversations = items;
        self.next_page_token = next_token;
        self.loading = false;
        self.loading_more = false;
        self.clamp_selection();
    }

    pub fn append_page(&mut self, items: Vec<ConversationSummary>, next_token: Option<String>) {
        for item in items {
            if !self.conversations.iter().any(|c| c.id == item.id) {
                self.conversations.push(item);
            }
        }
        self.next_page_token = next_token;
        self.loading_more = false;
        self.clamp_selection();
    }

    /// Ordered display list: pinned conversations first, then recent, filtered by `filter_query`.
    pub fn visible_items(&self) -> Vec<&ConversationSummary> {
        let q = self.filter_query.trim().to_ascii_lowercase();
        let mut pinned = Vec::new();
        let mut recent = Vec::new();
        for c in &self.conversations {
            if !q.is_empty() && !c.title.to_ascii_lowercase().contains(&q) {
                continue;
            }
            if c.pinned {
                pinned.push(c);
            } else {
                recent.push(c);
            }
        }
        pinned.extend(recent);
        pinned
    }

    pub fn selected_conversation(&self) -> Option<&ConversationSummary> {
        let vis = self.visible_items();
        vis.get(self.selected).copied()
    }

    pub fn move_selection(&mut self, delta: i32) -> bool {
        let len = self.visible_items().len();
        if len == 0 {
            self.selected = 0;
            return false;
        }
        let next = (self.selected as i32 + delta).clamp(0, len as i32 - 1) as usize;
        self.selected = next;
        // Return true if near bottom and we can load another page
        self.next_page_token.is_some() && !self.loading_more && next + 3 >= len
    }

    pub fn select_by_id(&mut self, cid: &str) {
        if let Some(pos) = self.visible_items().iter().position(|c| c.id == cid) {
            self.selected = pos;
        }
    }

    pub fn clamp_selection(&mut self) {
        let len = self.visible_items().len();
        if len == 0 {
            self.selected = 0;
            self.scroll = 0;
        } else if self.selected >= len {
            self.selected = len - 1;
        }
    }

    pub fn start_inline_rename(&mut self) -> bool {
        let Some(conv) = self.selected_conversation() else {
            return false;
        };
        self.inline_rename = Some(InlineRename {
            cid: conv.id.clone(),
            text: sanitize_single_line(&conv.title),
        });
        true
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        is_drawer: bool,
        focused: bool,
        active_cid: Option<&str>,
        storage: Option<&StorageQuota>,
        theme: &Theme,
        icons: &Icons,
        spinner_tick: u64,
        layout: &mut FrameLayout,
    ) {
        if area.width < 12 || area.height < 5 {
            return;
        }

        let inner = if is_drawer {
            frame.render_widget(Clear, area);
            let border = Block::default()
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(if focused { theme.accent } else { theme.muted })
                .title(Span::styled(" Chats ", theme.accent_bold));
            let inner = border.inner(area);
            frame.render_widget(border, area);
            inner
        } else {
            area
        };

        if inner.height < 4 || inner.width < 10 {
            return;
        }

        let mut y = inner.y;
        let bottom_y = inner.y + inner.height;

        // Top row of persistent wide sidebar: `✦ bard`
        if !is_drawer {
            let brand = Line::from(vec![
                Span::raw(" "),
                Span::styled(format!("{} ", icons.spark), theme.brand_spark),
                Span::styled("bard", theme.brand_name),
            ]);
            frame.render_widget(Paragraph::new(brand), Rect::new(inner.x, y, inner.width, 1));
            y += 2;
        }

        // Search / filter bar row
        if y < bottom_y {
            let search_line = if self.filter_active {
                Line::from(vec![
                    Span::raw(" "),
                    Span::styled("/ ", theme.accent_bold),
                    Span::styled(self.filter_query.clone(), theme.fg),
                    Span::styled(icons.stream_cursor, theme.accent),
                ])
            } else if !self.filter_query.is_empty() {
                Line::from(vec![
                    Span::raw(" "),
                    Span::styled(format!("/ {}", self.filter_query), theme.accent),
                ])
            } else {
                let left = " / Search";
                let right = "^F ";
                let gap = (inner.width as usize).saturating_sub(left.width() + right.width());
                Line::from(vec![
                    Span::styled(" /", theme.status_key),
                    Span::styled(" Search", theme.muted),
                    Span::raw(" ".repeat(gap)),
                    Span::styled(right, theme.status_key),
                ])
            };
            frame.render_widget(
                Paragraph::new(search_line),
                Rect::new(inner.x, y, inner.width, 1),
            );
            y += 2;
        }

        // Reserve bottom row for footer (filter escalate hint OR storage quota)
        let footer_h = if self.filter_active || storage.is_some() {
            1u16
        } else {
            0u16
        };
        let list_h = bottom_y.saturating_sub(y + footer_h);

        // Build structured display rows (headers + conversation rows)
        let vis: Vec<ConversationSummary> = self.visible_items().into_iter().cloned().collect();
        let pinned_count = vis.iter().filter(|c| c.pinned).count();

        enum RowEntry {
            Header(&'static str),
            Spacer,
            Conv(usize),
            LoadingMore,
        }

        let mut entries: Vec<RowEntry> = Vec::new();
        let mut selected_row_idx: usize = 0;

        if pinned_count > 0 {
            entries.push(RowEntry::Header("PINNED"));
            for i in 0..pinned_count {
                if i == self.selected {
                    selected_row_idx = entries.len();
                }
                entries.push(RowEntry::Conv(i));
            }
            if pinned_count < vis.len() {
                entries.push(RowEntry::Spacer);
            }
        }
        if pinned_count < vis.len() {
            entries.push(RowEntry::Header("RECENT"));
            for i in pinned_count..vis.len() {
                if i == self.selected {
                    selected_row_idx = entries.len();
                }
                entries.push(RowEntry::Conv(i));
            }
        }
        if self.loading_more {
            entries.push(RowEntry::LoadingMore);
        }

        // Adjust scroll window so selected row stays in view
        let max_rows = list_h as usize;
        if max_rows > 0 {
            if selected_row_idx < self.scroll {
                self.scroll = selected_row_idx;
            } else if selected_row_idx >= self.scroll + max_rows {
                self.scroll = selected_row_idx + 1 - max_rows;
            }
        }

        if vis.is_empty() && list_h > 0 {
            let msg = if self.loading {
                format!(" {} loading chats…", icons.spinner_frame(spinner_tick))
            } else if !self.filter_query.is_empty() {
                " No matching titles".to_string()
            } else {
                " No conversations yet".to_string()
            };
            frame.render_widget(
                Paragraph::new(Line::from(Span::styled(msg, theme.muted))),
                Rect::new(inner.x, y, inner.width, 1),
            );
        } else {
            for (offset, entry) in entries
                .iter()
                .skip(self.scroll)
                .take(max_rows)
                .enumerate()
            {
                let row_y = y + offset as u16;
                let row_rect = Rect::new(inner.x, row_y, inner.width, 1);
                match entry {
                    RowEntry::Header(label) => {
                        let style = if *label == "PINNED" {
                            theme.section_pinned
                        } else {
                            theme.section_recent
                        };
                        let line = Line::from(vec![
                            Span::raw(" "),
                            Span::styled(*label, style),
                        ]);
                        frame.render_widget(Paragraph::new(line), row_rect);
                    }
                    RowEntry::Spacer => {}
                    RowEntry::LoadingMore => {
                        let line = Line::from(vec![
                            Span::raw(" "),
                            Span::styled(
                                format!("{} loading", icons.spinner_frame(spinner_tick)),
                                theme.muted,
                            ),
                        ]);
                        frame.render_widget(Paragraph::new(line), row_rect);
                    }
                    RowEntry::Conv(idx) => {
                        let conv = &vis[*idx];
                        let is_selected = *idx == self.selected;
                        let is_active = active_cid == Some(conv.id.as_str());

                        // Inline rename edit inside this row
                        if let Some(ref ren) = self.inline_rename {
                            if ren.cid == conv.id {
                                let w = inner.width.saturating_sub(4) as usize;
                                let val = truncate_end(&ren.text, w, icons.ellipsis);
                                let line = Line::from(vec![
                                    Span::styled(icons.select_bar, theme.accent),
                                    Span::raw(" "),
                                    Span::styled(val, theme.accent_bold),
                                    Span::styled(icons.stream_cursor, theme.accent),
                                ]);
                                frame.render_widget(Paragraph::new(line), row_rect);
                                continue;
                            }
                        }

                        layout.push_hit(row_rect, ClickTarget::SidebarRow(*idx));

                        let marker = if is_selected {
                            if focused {
                                Span::styled(icons.select_bar, theme.accent)
                            } else {
                                Span::styled(icons.select_bar, theme.muted)
                            }
                        } else if is_active {
                            Span::styled(icons.dot, theme.active_dot)
                        } else {
                            Span::raw(" ")
                        };

                        let pin_prefix = if conv.pinned {
                            format!("{} ", icons.pin)
                        } else {
                            String::new()
                        };
                        let rel_time = format_relative_time(conv.updated_at);
                        let time_reserve = if rel_time.is_empty() {
                            1
                        } else {
                            rel_time.width() + 2
                        };
                        let title_budget = (inner.width as usize)
                            .saturating_sub(2 + pin_prefix.width() + time_reserve)
                            .max(6);
                        let clean_title = sanitize_single_line(&conv.title);
                        let title = truncate_end(&clean_title, title_budget, icons.ellipsis);

                        let title_style = if is_selected && focused {
                            theme.selected_row
                        } else if is_selected {
                            theme.unfocused_selected_row
                        } else if is_active {
                            theme.fg_bold
                        } else {
                            theme.fg
                        };

                        let left_w = 1 + 1 + pin_prefix.width() + title.width();
                        let gap = (inner.width as usize)
                            .saturating_sub(left_w + rel_time.width() + 1);

                        let mut spans = vec![marker, Span::raw(" ")];
                        if !pin_prefix.is_empty() {
                            spans.push(Span::styled(pin_prefix, theme.pin));
                        }
                        spans.push(Span::styled(title, title_style));
                        if !rel_time.is_empty() {
                            spans.push(Span::raw(" ".repeat(gap)));
                            spans.push(Span::styled(rel_time, theme.muted));
                        }

                        frame.render_widget(Paragraph::new(Line::from(spans)), row_rect);
                    }
                }
            }
        }

        // Bottom row: filter escalate hint or Google storage quota
        if footer_h > 0 {
            let fy = bottom_y - 1;
            let footer_rect = Rect::new(inner.x, fy, inner.width, 1);
            if self.filter_active {
                let line = Line::from(vec![
                    Span::raw(" "),
                    Span::styled("⏎ ", theme.fg),
                    Span::styled("search all history", theme.muted),
                ]);
                frame.render_widget(Paragraph::new(line), footer_rect);
            } else if let Some(q) = storage {
                let txt = format!(
                    " {} / {}",
                    format_bytes_short(q.used_bytes),
                    format_bytes_short(q.total_bytes)
                );
                frame.render_widget(
                    Paragraph::new(Line::from(Span::styled(txt, theme.muted))),
                    footer_rect,
                );
            }
        }
    }
}
