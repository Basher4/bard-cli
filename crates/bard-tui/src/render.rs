use crate::action::{ConnectionState, Focus, QuitState, ToastKind};
use crate::app::App;
use crate::fuzzy::{format_relative_time, sanitize_single_line, truncate_end, truncate_middle};
use crate::keymap::context_hints;
use crate::layout::{Breakpoint, ClickTarget, FrameLayout};
use crate::overlays::render_overlay;
use crate::transcript::abbreviate_model;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};
use ratatui::Frame;
use unicode_width::UnicodeWidthStr;

pub fn render(app: &mut App, frame: &mut Frame) {
    let area = frame.area();
    if area.width < 16 || area.height < 6 {
        frame.render_widget(
            Paragraph::new("Terminal too small for bard-cli TUI"),
            area,
        );
        return;
    }

    let bp = Breakpoint::from_width(area.width);
    // Track breakpoint transitions cleanly:
    // - Initial frame: open persistent sidebar on Wide (unless `never`), keep drawer closed on Medium/Narrow (unless `always`).
    // - Resizing below Wide auto-collapses the sidebar so it doesn't obscure the transcript.
    if app.last_breakpoint != Some(bp) {
        if app.last_breakpoint.is_none() {
            app.sidebar_open = match app.config.ui.sidebar.as_str() {
                "never" => false,
                "always" => true,
                _ => bp == Breakpoint::Wide,
            };
        } else if bp != Breakpoint::Wide && app.last_breakpoint == Some(Breakpoint::Wide) {
            app.sidebar_open = false;
            if app.focus == Focus::Sidebar {
                app.focus = Focus::Transcript;
            }
        }
        app.last_breakpoint = Some(bp);
    }

    let narrow = bp == Breakpoint::Narrow;
    let has_find = app.transcript.find.is_some();
    let has_chips = app.composer.has_chips(app.queued_prompt.is_some());

    // Measure desired composer rows using estimated main width
    let est_main_w = if app.sidebar_open && bp == Breakpoint::Wide && app.config.ui.sidebar != "never" {
        area.width.saturating_sub(if area.width >= 140 { 35 } else { 31 })
    } else {
        area.width
    };
    let desired_input = app.composer.desired_rows(est_main_w);

    let mut layout = FrameLayout::compute(
        area,
        app.sidebar_open,
        &app.config.ui.sidebar,
        has_find,
        has_chips,
        desired_input,
    );

    if !layout.sidebar_visible && app.focus == Focus::Sidebar {
        app.focus = Focus::Transcript;
    }

    // 1. Persistent wide sidebar + subtle single-column vertical divider
    if layout.sidebar_visible && !layout.sidebar_is_drawer {
        let active_cid = (!app.context.cid.is_empty()).then_some(app.context.cid.as_str());
        let storage = app.account.as_ref().and_then(|a| a.storage.as_ref());
        app.sidebar.render(
            frame,
            layout.sidebar,
            false,
            app.focus == Focus::Sidebar && app.overlay.is_none(),
            active_cid,
            storage,
            &app.theme,
            &app.icons,
            app.spinner_tick,
            &mut layout,
        );
        render_vertical_divider(frame, layout.sidebar_divider, &app.theme);
    }

    // 2. Top header bar
    if layout.header.height > 0 {
        render_header(app, frame, layout.header, bp);
    }

    // 3. Transcript or intentional Empty State
    let transcript_focused = app.focus == Focus::Transcript && app.overlay.is_none();
    if app.transcript.is_empty() {
        render_empty_state(app, frame, layout.transcript, transcript_focused, narrow, &mut layout);
    } else {
        app.transcript.render(
            frame,
            layout.transcript,
            narrow,
            transcript_focused,
            &app.theme,
            &app.icons,
            app.spinner_tick,
            &mut layout,
        );
    }

    // 4. Floating pills on bottom row of transcript (`↓ new output · G` centered, Toast right-aligned)
    if layout.transcript.height > 0 {
        let pill_y = layout.transcript.y + layout.transcript.height - 1;
        if app.transcript.has_unseen_output() {
            render_new_output_pill(app, frame, layout.transcript, pill_y, &mut layout);
        }
        if let Some(ref toast) = app.toast {
            if !toast.is_expired() {
                render_toast(app, frame, layout.transcript, pill_y, toast);
            }
        }
    }

    // 5. Local transcript find bar (when open)
    if layout.find_bar.height > 0 {
        render_find_bar(app, frame, layout.find_bar);
    }

    // 6. Multi-line composer (rule + chips + input + completion popup)
    let composer_focused = app.focus == Focus::Composer && app.overlay.is_none();
    let connecting = matches!(app.conn_state, ConnectionState::Connecting { .. });
    app.composer.render(
        frame,
        layout.composer_rule,
        layout.composer_chips,
        layout.composer_input,
        composer_focused,
        connecting,
        app.stream.is_some(),
        app.temporary,
        &app.resolved_model_label,
        app.gem_name.as_deref(),
        app.queued_prompt.as_deref(),
        narrow,
        &app.theme,
        &app.icons,
        &mut layout,
    );

    // 7. Drawer sidebar on Medium/Narrow floats over transcript
    if layout.sidebar_visible && layout.sidebar_is_drawer {
        let active_cid = (!app.context.cid.is_empty()).then_some(app.context.cid.as_str());
        let storage = app.account.as_ref().and_then(|a| a.storage.as_ref());
        app.sidebar.render(
            frame,
            layout.sidebar,
            true,
            app.focus == Focus::Sidebar && app.overlay.is_none(),
            active_cid,
            storage,
            &app.theme,
            &app.icons,
            app.spinner_tick,
            &mut layout,
        );
    }

    // 8. Bottom status bar
    render_status_bar(app, frame, layout.status_bar, narrow, layout.compact_height);

    // 9. Active floating overlay (dims everything underneath)
    if let Some(ref overlay) = app.overlay {
        render_overlay(
            frame,
            area,
            overlay,
            app.focus,
            app.models_catalog.as_ref(),
            &app.resolved_model_label,
            &app.gems,
            app.gem_id.as_deref(),
            &app.memories,
            app.account.as_ref(),
            &app.theme,
            &app.icons,
            app.spinner_tick,
        );
    }

    app.layout = layout;
}

fn render_vertical_divider(frame: &mut Frame, area: Rect, theme: &crate::theme::Theme) {
    let buf = frame.buffer_mut();
    for y in area.y..area.y.saturating_add(area.height) {
        if let Some(cell) = buf.cell_mut((area.x, y)) {
            cell.set_symbol("│").set_style(theme.muted);
        }
    }
}

fn render_header(app: &App, frame: &mut Frame, area: Rect, bp: Breakpoint) {
    if area.width < 10 || area.height == 0 {
        return;
    }

    let raw_title = app
        .title
        .as_deref()
        .map(sanitize_single_line)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if app.context.is_empty() {
                "New chat".to_string()
            } else {
                app.context.cid.clone()
            }
        });

    let is_pinned = !app.context.is_empty()
        && app
            .sidebar
            .conversations
            .iter()
            .any(|c| c.id == app.context.cid && c.pinned);

    let pin_str = if is_pinned {
        format!(" {}", app.icons.pin)
    } else {
        String::new()
    };

    let waiting = app.waiting_summary();
    let (left_prefix, right_text, is_waiting) = match bp {
        Breakpoint::Wide => {
            if let Some(msg) = waiting {
                (
                    String::new(),
                    format!("{} {msg}", app.icons.spinner_frame(app.spinner_tick)),
                    true,
                )
            } else if matches!(app.conn_state, ConnectionState::Failed(_)) {
                (
                    String::new(),
                    format!("{} disconnected (^R retry)", app.icons.error),
                    false,
                )
            } else {
                let email = app.account_email().unwrap_or_default();
                (String::new(), email, false)
            }
        }
        Breakpoint::Medium => {
            if let Some(msg) = waiting {
                (
                    format!("{} bard  ", app.icons.spark),
                    format!("{} {msg}", app.icons.spinner_frame(app.spinner_tick)),
                    true,
                )
            } else {
                (
                    format!("{} bard  ", app.icons.spark),
                    "^B chats".to_string(),
                    false,
                )
            }
        }
        Breakpoint::Narrow => {
            if let Some(msg) = waiting {
                (
                    String::new(),
                    format!("{} {msg}", app.icons.spinner_frame(app.spinner_tick)),
                    true,
                )
            } else {
                (String::new(), abbreviate_model(&app.resolved_model_label), false)
            }
        }
    };

    let total = area.width as usize;
    let right_max = if is_waiting {
        (total / 2).max(16)
    } else {
        (total / 3).max(8)
    };
    let right_cut = if total < 30 {
        String::new()
    } else {
        truncate_end(&right_text, right_max, app.icons.ellipsis)
    };

    let title_budget = total
        .saturating_sub(2 + left_prefix.width() + pin_str.width() + right_cut.width() + 2)
        .max(6);
    let title_cut = truncate_middle(&raw_title, title_budget, app.icons.ellipsis);

    let left_w = 1 + left_prefix.width() + title_cut.width() + pin_str.width();
    let gap = total.saturating_sub(left_w + right_cut.width() + 1);

    let mut spans = vec![Span::raw(" ")];
    if !left_prefix.is_empty() {
        spans.push(Span::styled(format!("{} ", app.icons.spark), app.theme.brand_spark));
        spans.push(Span::styled("bard  ", app.theme.brand_name));
    }
    spans.push(Span::styled(title_cut, app.theme.fg_bold));
    if !pin_str.is_empty() {
        spans.push(Span::styled(pin_str, app.theme.pin));
    }
    if !right_cut.is_empty() {
        let right_style = if is_waiting {
            app.theme.accent
        } else if matches!(app.conn_state, ConnectionState::Failed(_)) {
            app.theme.danger
        } else {
            match bp {
                Breakpoint::Narrow => app.theme.model_badge,
                Breakpoint::Medium => app.theme.status_key,
                Breakpoint::Wide => app.theme.muted,
            }
        };
        spans.push(Span::raw(" ".repeat(gap)));
        spans.push(Span::styled(right_cut, right_style));
    }

    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn render_empty_state(
    app: &mut App,
    frame: &mut Frame,
    area: Rect,
    focused: bool,
    narrow: bool,
    layout: &mut FrameLayout,
) {
    if area.height < 6 || area.width < 20 {
        return;
    }

    // If user opened/resumed a conversation and we're waiting for its turns, show a crisp loading view
    if app.loading_conversation {
        let mid_y = area.y + area.height / 2;
        let label = app
            .title
            .as_deref()
            .map(sanitize_single_line)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| app.context.cid.clone());
        let line = Line::from(vec![
            Span::styled(
                format!("{} ", app.icons.spinner_frame(app.spinner_tick)),
                app.theme.accent,
            ),
            Span::styled(
                format!(
                    "Loading conversation \"{}\"…",
                    truncate_end(&label, area.width.saturating_sub(28) as usize, app.icons.ellipsis)
                ),
                app.theme.muted,
            ),
        ])
        .centered();
        frame.render_widget(Paragraph::new(line), Rect::new(area.x, mid_y, area.width, 1));
        return;
    }

    let recents: Vec<_> = app.sidebar.conversations.iter().take(5).cloned().collect();
    if !recents.is_empty() && app.transcript.empty_recent_selected >= recents.len() {
        app.transcript.empty_recent_selected = recents.len() - 1;
    }

    let block_w = if narrow {
        area.width.saturating_sub(2)
    } else {
        area.width.saturating_sub(6).min(56)
    };
    let start_x = area.x + (area.width.saturating_sub(block_w)) / 2;
    let has_status_row = app.waiting_summary().is_some()
        || matches!(app.conn_state, ConnectionState::Failed(_));
    let content_h = 4
        + if has_status_row { 2 } else { 0 }
        + if recents.is_empty() {
            0
        } else {
            recents.len() as u16 + 2
        };
    let top_y = area.y + ((area.height as f32 * 0.28) as u16).min(area.height.saturating_sub(content_h));

    // Centered brand title
    let brand = Line::from(vec![
        Span::styled(format!("{} ", app.icons.spark), app.theme.brand_spark),
        Span::styled("bard", app.theme.brand_name),
    ])
    .centered();
    frame.render_widget(Paragraph::new(brand), Rect::new(start_x, top_y, block_w, 1));

    // Model · email subtitle
    let email = app
        .account_email()
        .unwrap_or_else(|| "Gemini Web".to_string());
    let subtitle = Line::from(vec![
        Span::styled(app.resolved_model_label.clone(), app.theme.model_badge),
        Span::styled(format!(" {} ", app.icons.dot), app.theme.muted),
        Span::styled(
            truncate_end(
                &email,
                (block_w as usize)
                    .saturating_sub(app.resolved_model_label.width() + 4)
                    .max(8),
                app.icons.ellipsis,
            ),
            app.theme.muted,
        ),
    ])
    .centered();
    if top_y + 1 < area.y + area.height {
        frame.render_widget(Paragraph::new(subtitle), Rect::new(start_x, top_y + 1, block_w, 1));
    }

    let mut y = top_y + 3;

    // Live connection / loading / error banner right below the brand header
    if let Some(msg) = app.waiting_summary() {
        if y < area.y + area.height {
            let line = Line::from(vec![
                Span::styled(
                    format!("{} ", app.icons.spinner_frame(app.spinner_tick)),
                    app.theme.accent,
                ),
                Span::styled(
                    truncate_end(&msg, (block_w as usize).saturating_sub(3), app.icons.ellipsis),
                    app.theme.muted,
                ),
            ])
            .centered();
            frame.render_widget(Paragraph::new(line), Rect::new(start_x, y, block_w, 1));
            y += 2;
        }
    } else if let ConnectionState::Failed(ref err) = app.conn_state {
        if y + 1 < area.y + area.height {
            let err_line = Line::from(vec![
                Span::styled(format!("{} ", app.icons.error), app.theme.danger_bold),
                Span::styled(
                    truncate_end(err, (block_w as usize).saturating_sub(3), app.icons.ellipsis),
                    app.theme.danger,
                ),
            ])
            .centered();
            let hint_line = Line::from(vec![
                Span::styled("^R", app.theme.status_key),
                Span::styled(" retry / re-import from browser", app.theme.muted),
            ])
            .centered();
            frame.render_widget(Paragraph::new(err_line), Rect::new(start_x, y, block_w, 1));
            frame.render_widget(Paragraph::new(hint_line), Rect::new(start_x, y + 1, block_w, 1));
            y += 3;
        }
    }

    // Focusable Recent list (at most 5 items)
    if !recents.is_empty() && y + 2 < area.y + area.height {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(" Recent", app.theme.section_recent))),
            Rect::new(start_x, y, block_w, 1),
        );
        y += 1;

        for (idx, conv) in recents.iter().enumerate() {
            if y >= area.y + area.height.saturating_sub(2) {
                break;
            }
            let is_sel = focused && idx == app.transcript.empty_recent_selected;
            let marker = if is_sel {
                Span::styled(app.icons.select_bar, app.theme.accent)
            } else {
                Span::raw(" ")
            };
            let rel = format_relative_time(conv.updated_at);
            let title_budget = (block_w as usize)
                .saturating_sub(3 + rel.width() + 2)
                .max(8);
            let title = truncate_end(
                &sanitize_single_line(&conv.title),
                title_budget,
                app.icons.ellipsis,
            );
            let gap = (block_w as usize).saturating_sub(2 + title.width() + rel.width() + 1);

            let row_rect = Rect::new(start_x, y, block_w, 1);
            layout.push_hit(row_rect, ClickTarget::EmptyRecentRow(idx));

            let line = Line::from(vec![
                marker,
                Span::raw(" "),
                Span::styled(
                    title,
                    if is_sel {
                        app.theme.selected_row
                    } else {
                        app.theme.fg
                    },
                ),
                Span::raw(" ".repeat(gap)),
                Span::styled(rel, app.theme.muted),
            ]);
            frame.render_widget(Paragraph::new(line), row_rect);
            y += 1;
        }
        y += 1;
    }

    // Subtle 4-hint strip
    if y < area.y + area.height {
        let mut hints = vec![
            Span::styled("^P", app.theme.status_key),
            Span::styled(" commands   ", app.theme.muted),
            Span::styled("^T", app.theme.brand_spark),
            Span::styled(" model   ", app.theme.muted),
            Span::styled("@", app.theme.gem_badge),
            Span::styled(" attach", app.theme.muted),
        ];
        if !recents.is_empty() && !narrow {
            hints.push(Span::raw("   "));
            hints.push(Span::styled("tab", app.theme.warn));
            hints.push(Span::styled(" recent", app.theme.muted));
        }
        frame.render_widget(
            Paragraph::new(Line::from(hints).centered()),
            Rect::new(start_x, y, block_w, 1),
        );
    }
}

fn render_new_output_pill(
    app: &App,
    frame: &mut Frame,
    transcript_area: Rect,
    y: u16,
    layout: &mut FrameLayout,
) {
    let text = format!(" {} new output {} G ", app.icons.down_arrow, app.icons.dot);
    let w = (text.width() as u16).min(transcript_area.width);
    let x = transcript_area.x + (transcript_area.width.saturating_sub(w)) / 2;
    let rect = Rect::new(x, y, w, 1);
    frame.render_widget(Clear, rect);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(text, app.theme.accent_bold))),
        rect,
    );
    layout.push_hit(rect, ClickTarget::ScrollToBottom);
}

fn render_toast(
    app: &App,
    frame: &mut Frame,
    transcript_area: Rect,
    y: u16,
    toast: &crate::action::Toast,
) {
    let (icon, style) = match toast.kind {
        ToastKind::Ok => (app.icons.ok, app.theme.ok),
        ToastKind::Info => (app.icons.spark, app.theme.accent),
        ToastKind::Warn => (app.icons.return_arrow, app.theme.warn),
        ToastKind::Error => (app.icons.error, app.theme.danger),
    };
    let max_msg = (transcript_area.width as usize).saturating_sub(8).min(48);
    let msg = truncate_end(&sanitize_single_line(&toast.message), max_msg, app.icons.ellipsis);
    let total_w = (icon.width() + 1 + msg.width() + 2) as u16;
    if total_w >= transcript_area.width {
        return;
    }
    let x = transcript_area.x + transcript_area.width.saturating_sub(total_w + 1);
    let rect = Rect::new(x, y, total_w, 1);
    frame.render_widget(Clear, rect);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::raw(" "),
            Span::styled(icon, style),
            Span::raw(" "),
            Span::styled(msg, app.theme.fg),
            Span::raw(" "),
        ])),
        rect,
    );
}

fn render_find_bar(app: &App, frame: &mut Frame, area: Rect) {
    let Some(ref find) = app.transcript.find else {
        return;
    };
    let count_str = if find.query.is_empty() {
        String::new()
    } else if find.hits.is_empty() {
        "no matches".to_string()
    } else {
        format!("{}/{}", find.current + 1, find.hits.len())
    };
    let hidden_str = if find.hidden_in_thoughts > 0 {
        format!("  +{} in thoughts · t", find.hidden_in_thoughts)
    } else {
        String::new()
    };

    let line = Line::from(vec![
        Span::raw("  "),
        Span::styled("/ ", app.theme.accent_bold),
        Span::styled(find.query.clone(), app.theme.fg),
        Span::raw("  "),
        Span::styled(count_str, app.theme.muted),
        Span::styled(hidden_str, app.theme.thought),
    ]);
    frame.render_widget(Paragraph::new(line), area);
    if find.active_input {
        let cx = area.x + 4 + (find.query.width() as u16).min(area.width.saturating_sub(8));
        frame.set_cursor_position((cx, area.y));
    }
}

fn render_status_bar(
    app: &App,
    frame: &mut Frame,
    area: Rect,
    narrow: bool,
    compact_height: bool,
) {
    if area.width < 10 || area.height == 0 {
        return;
    }

    if matches!(app.quit, QuitState::ArmedAt(_)) {
        let line = Line::from(vec![
            Span::raw(" "),
            Span::styled("Press ^C again to quit", app.theme.warn_bold),
        ]);
        frame.render_widget(Paragraph::new(line), area);
        return;
    }

    let empty_has_recents = app.transcript.is_empty() && !app.sidebar.conversations.is_empty();
    let hints = context_hints(
        app.focus,
        app.stream.is_some(),
        app.queued_prompt.is_some(),
        narrow,
        app.keyboard_enhanced,
        empty_has_recents,
    );

    let right_help = "? help ";
    let max_left = (area.width as usize).saturating_sub(right_help.width() + 2);

    let mut spans = vec![Span::raw(" ")];
    let mut used = 1usize;

    if compact_height {
        if let Some(ref title) = app.title {
            let cut = truncate_end(&sanitize_single_line(title), 18, app.icons.ellipsis);
            used += cut.width() + 3;
            spans.push(Span::styled(cut, app.theme.fg_bold));
            spans.push(Span::styled(" │ ", app.theme.muted));
        }
    }

    let key_style = if app.stream.is_some() {
        app.theme.warn
    } else {
        app.theme.status_key
    };
    for (idx, (key, label)) in hints.iter().enumerate() {
        let seg_w = key.width() + 1 + label.width() + if idx > 0 { 2 } else { 0 };
        if used + seg_w > max_left {
            break;
        }
        if idx > 0 {
            spans.push(Span::raw("  "));
        }
        spans.push(Span::styled(*key, key_style));
        spans.push(Span::raw(" "));
        spans.push(Span::styled(*label, app.theme.muted));
        used += seg_w;
    }

    let gap = (area.width as usize).saturating_sub(used + right_help.width());
    spans.push(Span::raw(" ".repeat(gap)));
    spans.push(Span::styled("?", app.theme.status_help_key));
    spans.push(Span::styled(" help ", app.theme.muted));

    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}
