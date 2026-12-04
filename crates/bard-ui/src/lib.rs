pub mod clipboard;
pub mod json;
pub mod markdown;
pub mod plain;
pub mod presenter;
pub mod repl;
pub mod terminal;

pub use clipboard::{copy_to_clipboard, extract_last_code_block};
pub use presenter::{build_presenter, OutputMode, Presenter, TurnHeader};
pub use repl::{ReplFrontend, ReplOptions};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::render_markdown_full;

    #[test]
    fn extracts_last_fenced_code_block() {
        let md = "First:\n```python\nprint(1)\n```\nSecond:\n```rust\nfn main() {}\n```\nDone.";
        assert_eq!(extract_last_code_block(md).as_deref(), Some("fn main() {}"));
    }

    #[test]
    fn renders_markdown_preserving_text() {
        let rendered = render_markdown_full("# Title\n\n- **Bold** and `code`\n\n```rs\nlet x = 1;\n```\n");
        assert!(rendered.contains("Title"));
        assert!(rendered.contains("Bold"));
        assert!(rendered.contains("code"));
        assert!(rendered.contains("let x = 1;"));
    }
}
