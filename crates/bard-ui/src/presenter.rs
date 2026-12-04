use crate::json::JsonPresenter;
use crate::plain::PlainPresenter;
use crate::terminal::TerminalPresenter;
use bard_core::{
    AccountInfo, ConversationDetail, ConversationSummary, Gem, MemoryItem, ModelCatalog, SearchHit,
    TurnResult,
};
use std::io::IsTerminal;

/// Presentation-layer selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputMode {
    /// Rich ANSI terminal when stdout is a TTY, plain text when piped.
    Auto,
    /// Force rich ANSI terminal rendering.
    Terminal,
    /// Raw unformatted text (ideal for scripts/pipes).
    Plain,
    /// Structured JSON output.
    Json,
}

#[derive(Debug, Clone, Default)]
pub struct TurnHeader {
    pub model_label: Option<String>,
    pub temporary: bool,
    pub attachment_names: Vec<String>,
}

/// Frontend-agnostic presentation contract.
///
/// Implementing this trait allows plugging in any UI (scrolling terminal REPL,
/// raw pipe output, JSON emitter, full-screen `ratatui` TUI, GUI, etc.) without
/// touching `bard-core` or CLI command orchestration.
pub trait Presenter: Send {
    fn show_thoughts(&self) -> bool;
    fn set_show_thoughts(&mut self, enabled: bool);

    fn on_status(&mut self, message: &str);
    fn on_info(&mut self, message: &str);
    fn on_error(&mut self, message: &str);

    fn on_stream_start(&mut self, header: &TurnHeader);
    fn on_thought_delta(&mut self, delta: &str);
    fn on_text_delta(&mut self, delta: &str);
    fn on_turn_complete(&mut self, result: &TurnResult);

    fn show_conversations(&mut self, items: &[ConversationSummary]);
    fn show_search_results(&mut self, query: &str, hits: &[SearchHit]);
    fn show_conversation(&mut self, detail: &ConversationDetail);
    fn show_models(&mut self, catalog: &ModelCatalog);
    fn show_gems(&mut self, gems: &[Gem]);
    fn show_memories(&mut self, memories: &[MemoryItem]);
    fn show_account(&mut self, info: &AccountInfo);
}

pub fn build_presenter(mode: OutputMode, show_thoughts: bool) -> Box<dyn Presenter> {
    let resolved = match mode {
        OutputMode::Auto => {
            if std::io::stdout().is_terminal() {
                OutputMode::Terminal
            } else {
                OutputMode::Plain
            }
        }
        other => other,
    };

    match resolved {
        OutputMode::Terminal => Box::new(TerminalPresenter::new(show_thoughts)),
        OutputMode::Plain => Box::new(PlainPresenter::new(show_thoughts)),
        OutputMode::Json => Box::new(JsonPresenter::new(show_thoughts)),
        OutputMode::Auto => unreachable!(),
    }
}
