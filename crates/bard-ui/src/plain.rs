use crate::presenter::{Presenter, TurnHeader};
use bard_core::{
    AccountInfo, ConversationDetail, ConversationSummary, Gem, MemoryItem, ModelCatalog, SearchHit,
    TurnResult,
};
use std::io::{self, Write};

/// Raw unformatted presenter for shell pipelines, redirections, and `--raw`.
pub struct PlainPresenter {
    show_thoughts: bool,
    in_thoughts: bool,
    started_text: bool,
}

impl PlainPresenter {
    pub fn new(show_thoughts: bool) -> Self {
        Self {
            show_thoughts,
            in_thoughts: false,
            started_text: false,
        }
    }
}

impl Presenter for PlainPresenter {
    fn show_thoughts(&self) -> bool {
        self.show_thoughts
    }

    fn set_show_thoughts(&mut self, enabled: bool) {
        self.show_thoughts = enabled;
    }

    fn on_status(&mut self, _message: &str) {}

    fn on_info(&mut self, message: &str) {
        eprintln!("{message}");
    }

    fn on_error(&mut self, message: &str) {
        eprintln!("error: {message}");
    }

    fn on_stream_start(&mut self, _header: &TurnHeader) {
        self.in_thoughts = false;
        self.started_text = false;
    }

    fn on_thought_delta(&mut self, delta: &str) {
        if !self.show_thoughts {
            return;
        }
        let mut err = io::stderr();
        if !self.in_thoughts {
            self.in_thoughts = true;
            let _ = writeln!(err, "<thinking>");
        }
        let _ = write!(err, "{delta}");
        let _ = err.flush();
    }

    fn on_text_delta(&mut self, delta: &str) {
        if self.in_thoughts && !self.started_text {
            let mut err = io::stderr();
            let _ = writeln!(err, "\n</thinking>");
            self.in_thoughts = false;
        }
        self.started_text = true;
        let mut out = io::stdout();
        let _ = write!(out, "{delta}");
        let _ = out.flush();
    }

    fn on_turn_complete(&mut self, _result: &TurnResult) {
        if self.in_thoughts && !self.started_text {
            eprintln!("\n</thinking>");
            self.in_thoughts = false;
        }
        let mut out = io::stdout();
        let _ = writeln!(out);
        let _ = out.flush();
    }

    fn show_conversations(&mut self, items: &[ConversationSummary]) {
        for item in items {
            println!("{}\t{}", item.id, item.title);
        }
    }

    fn show_search_results(&mut self, _query: &str, hits: &[SearchHit]) {
        for h in hits {
            println!("{}\t{}", h.conversation_id, h.title);
        }
    }

    fn show_conversation(&mut self, detail: &ConversationDetail) {
        print!("{}", detail.to_markdown());
    }

    fn show_models(&mut self, catalog: &ModelCatalog) {
        for m in &catalog.models {
            println!("{}\t{}\t{}", m.id, m.label, m.description);
        }
    }

    fn show_gems(&mut self, gems: &[Gem]) {
        for g in gems {
            println!("{}\t{}\t{}", g.id, g.name, g.description.replace('\n', " "));
        }
    }

    fn show_memories(&mut self, memories: &[MemoryItem]) {
        for m in memories {
            println!("{}\t{}", m.id, m.content);
        }
    }

    fn show_account(&mut self, info: &AccountInfo) {
        println!(
            "email={}\tsource={}\tcookies={}",
            info.email.as_deref().unwrap_or(""),
            info.cookie_source,
            info.cookie_count
        );
    }
}
