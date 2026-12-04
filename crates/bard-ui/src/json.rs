use crate::presenter::{Presenter, TurnHeader};
use bard_core::{
    AccountInfo, ConversationDetail, ConversationSummary, Gem, MemoryItem, ModelCatalog, SearchHit,
    TurnResult,
};
use serde_json::json;

/// Machine-readable JSON presenter for scripting and automation (`--json`).
pub struct JsonPresenter {
    show_thoughts: bool,
}

impl JsonPresenter {
    pub fn new(show_thoughts: bool) -> Self {
        Self { show_thoughts }
    }

    fn emit<T: serde::Serialize>(&self, value: &T) {
        if let Ok(s) = serde_json::to_string_pretty(value) {
            println!("{s}");
        }
    }
}

impl Presenter for JsonPresenter {
    fn show_thoughts(&self) -> bool {
        self.show_thoughts
    }

    fn set_show_thoughts(&mut self, enabled: bool) {
        self.show_thoughts = enabled;
    }

    fn on_status(&mut self, _message: &str) {}

    fn on_info(&mut self, message: &str) {
        eprintln!("{}", json!({ "info": message }));
    }

    fn on_error(&mut self, message: &str) {
        eprintln!("{}", json!({ "error": message }));
    }

    fn on_stream_start(&mut self, _header: &TurnHeader) {}
    fn on_thought_delta(&mut self, _delta: &str) {}
    fn on_text_delta(&mut self, _delta: &str) {}

    fn on_turn_complete(&mut self, result: &TurnResult) {
        self.emit(result);
    }

    fn show_conversations(&mut self, items: &[ConversationSummary]) {
        self.emit(&items);
    }

    fn show_search_results(&mut self, query: &str, hits: &[SearchHit]) {
        self.emit(&json!({ "query": query, "results": hits }));
    }

    fn show_conversation(&mut self, detail: &ConversationDetail) {
        self.emit(detail);
    }

    fn show_models(&mut self, catalog: &ModelCatalog) {
        self.emit(catalog);
    }

    fn show_gems(&mut self, gems: &[Gem]) {
        self.emit(&gems);
    }

    fn show_memories(&mut self, memories: &[MemoryItem]) {
        self.emit(&memories);
    }

    fn show_account(&mut self, info: &AccountInfo) {
        self.emit(info);
    }
}
