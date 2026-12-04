pub mod action;
pub mod app;
pub mod composer;
pub mod fuzzy;
pub mod keymap;
pub mod layout;
pub mod markdown;
pub mod overlays;
pub mod render;
pub mod sidebar;
pub mod terminal;
pub mod theme;
pub mod transcript;

pub use action::{ExitSummary, TuiOptions};
pub use app::run_tui;

#[cfg(test)]
mod tests {
    use crate::action::ThoughtsMode;
    use crate::layout::{Breakpoint, FrameLayout};
    use crate::theme::{Icons, Theme};
    use crate::transcript::Transcript;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    #[test]
    fn renders_transcript_across_breakpoints_with_test_backend() {
        for (cols, rows, expected_bp) in [
            (60, 20, Breakpoint::Narrow),
            (90, 28, Breakpoint::Medium),
            (130, 36, Breakpoint::Wide),
        ] {
            let backend = TestBackend::new(cols, rows);
            let mut terminal = Terminal::new(backend).unwrap();
            let mut tr = Transcript::new(ThoughtsMode::Collapsed, 100);
            let theme = Theme::ansi();
            let icons = Icons::unicode();

            tr.push_user_turn("你好世界 — How do I parse TOML in Rust?".into(), vec![]);
            let tid = tr.begin_assistant_turn(Some("4 Neon · high".into()));
            tr.append_thought_delta(tid, "Checking serde + toml crate usage");
            tr.append_text_delta(
                tid,
                "Use `toml` with `serde`:\n\n```rust\n#[derive(serde::Deserialize)]\nstruct Config { port: u16 }\n```\n",
            );

            let mut layout = FrameLayout::compute(
                ratatui::layout::Rect::new(0, 0, cols, rows),
                expected_bp == Breakpoint::Wide,
                "auto",
                false,
                false,
                1,
            );
            assert_eq!(layout.breakpoint, Some(expected_bp));

            terminal
                .draw(|f| {
                    tr.render(
                        f,
                        layout.transcript,
                        expected_bp == Breakpoint::Narrow,
                        true,
                        &theme,
                        &icons,
                        0,
                        &mut layout,
                    );
                })
                .unwrap();

            let buf = terminal.backend().buffer();
            let mut rendered = String::new();
            for y in 0..rows {
                for x in 0..cols {
                    rendered.push_str(buf[(x, y)].symbol());
                }
                rendered.push('\n');
            }
            assert!(rendered.contains("Gemini"));
            assert!(rendered.contains("struct Config"));
            assert!(rendered.contains("Thought"));
        }
    }

    #[test]
    fn renders_overlays_and_sidebar_cleanly() {
        use crate::action::Focus;
        use crate::overlays::{render_overlay, ConfirmDeleteState, Overlay, PaletteState};
        use crate::sidebar::Sidebar;
        use bard_core::ConversationSummary;

        let backend = TestBackend::new(120, 34);
        let mut terminal = Terminal::new(backend).unwrap();
        let theme = Theme::ansi();
        let icons = Icons::unicode();

        let mut sidebar = Sidebar::default();
        sidebar.replace_page(
            vec![
                ConversationSummary {
                    id: "c_1".into(),
                    title: "Rust async patterns".into(),
                    updated_at: Some(chrono::Utc::now().timestamp() - 120),
                    last_rcid: None,
                    pinned: true,
                },
                ConversationSummary {
                    id: "c_2".into(),
                    title: "Parsing TOML in Rust".into(),
                    updated_at: Some(chrono::Utc::now().timestamp() - 7200),
                    last_rcid: None,
                    pinned: false,
                },
            ],
            None,
        );

        let palette = Overlay::Palette(PaletteState::build(
            &sidebar.conversations,
            &[],
            Some("c_2"),
        ));

        let mut layout = FrameLayout::compute(
            ratatui::layout::Rect::new(0, 0, 120, 34),
            true,
            "auto",
            false,
            false,
            1,
        );

        terminal
            .draw(|f| {
                sidebar.render(
                    f,
                    layout.sidebar,
                    false,
                    true,
                    Some("c_2"),
                    None,
                    &theme,
                    &icons,
                    0,
                    &mut layout,
                );
                render_overlay(
                    f,
                    f.area(),
                    &palette,
                    Focus::Composer,
                    None,
                    "4 Neon",
                    &[],
                    None,
                    &[],
                    None,
                    &theme,
                    &icons,
                    0,
                );
            })
            .unwrap();

        let buf = terminal.backend().buffer();
        let mut rendered = String::new();
        for y in 0..34 {
            for x in 0..120 {
                rendered.push_str(buf[(x, y)].symbol());
            }
            rendered.push('\n');
        }
        assert!(rendered.contains("PINNED"));
        assert!(rendered.contains("RECENT"));
        assert!(rendered.contains("Commands"));
        assert!(rendered.contains("Switch model"));

        // Verify ConfirmDelete defaults to Cancel focused
        let confirm = Overlay::ConfirmDelete(ConfirmDeleteState {
            cid: "c_2".into(),
            title: "Parsing TOML in Rust".into(),
            delete_focused: false,
        });
        terminal
            .draw(|f| {
                render_overlay(
                    f,
                    f.area(),
                    &confirm,
                    Focus::Sidebar,
                    None,
                    "4 Neon",
                    &[],
                    None,
                    &[],
                    None,
                    &theme,
                    &icons,
                    0,
                );
            })
            .unwrap();
        let buf2 = terminal.backend().buffer();
        let mut rendered2 = String::new();
        for y in 0..34 {
            for x in 0..120 {
                rendered2.push_str(buf2[(x, y)].symbol());
            }
            rendered2.push('\n');
        }
        assert!(rendered2.contains("[ Cancel ]"));
        assert!(rendered2.contains("Delete conversation"));
    }
}
