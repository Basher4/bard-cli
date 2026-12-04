use std::io::Write;

const RESET: &str = "\x1b[0m";
const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[2m";
const ITALIC: &str = "\x1b[3m";
const CYAN: &str = "\x1b[36m";
const BRIGHT_CYAN: &str = "\x1b[96m";
const MAGENTA: &str = "\x1b[35m";
const GREEN: &str = "\x1b[32m";
const YELLOW: &str = "\x1b[33m";
const BLUE: &str = "\x1b[34m";
const BG_CODE: &str = "\x1b[48;5;236m";

/// Lightweight, line-buffered streaming ANSI Markdown renderer.
///
/// Buffers only the current incomplete line so text streams smoothly without
/// breaking ANSI styling across chunk boundaries.
#[derive(Default)]
pub struct StreamingMarkdown {
    line_buf: String,
    in_code_block: bool,
    code_lang: String,
}

impl StreamingMarkdown {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, delta: &str, out: &mut impl Write) {
        for ch in delta.chars() {
            if ch == '\n' {
                let line = std::mem::take(&mut self.line_buf);
                self.render_line(&line, out);
                let _ = writeln!(out);
                let _ = out.flush();
            } else {
                self.line_buf.push(ch);
            }
        }
    }

    pub fn finish(&mut self, out: &mut impl Write) {
        if !self.line_buf.is_empty() {
            let line = std::mem::take(&mut self.line_buf);
            self.render_line(&line, out);
            let _ = writeln!(out);
        }
        if self.in_code_block {
            let _ = write!(out, "{RESET}");
            self.in_code_block = false;
        }
        let _ = out.flush();
    }

    fn render_line(&mut self, line: &str, out: &mut impl Write) {
        let trimmed = line.trim_start();

        // Fenced code blocks
        if let Some(rest) = trimmed.strip_prefix("```") {
            if !self.in_code_block {
                self.in_code_block = true;
                let raw_lang = rest.trim();
                self.code_lang = normalize_code_lang(raw_lang);
                let label = if self.code_lang.is_empty() {
                    "code".to_string()
                } else {
                    self.code_lang.clone()
                };
                let _ = write!(out, "{DIM}╭─ {CYAN}{label}{RESET}{DIM} ────────────────────{RESET}");
            } else {
                self.in_code_block = false;
                self.code_lang.clear();
                let _ = write!(out, "{DIM}╰──────────────────────────────{RESET}");
            }
            return;
        }

        if self.in_code_block {
            let _ = write!(out, "{DIM}│ {RESET}{GREEN}{line}{RESET}");
            return;
        }

        // Horizontal rule
        if trimmed == "---" || trimmed == "***" || trimmed == "___" {
            let _ = write!(out, "{DIM}────────────────────────────────────────{RESET}");
            return;
        }

        // Headings
        if let Some(h) = trimmed.strip_prefix("### ") {
            let _ = write!(out, "{BOLD}{CYAN}{}{RESET}", render_inline(h));
            return;
        }
        if let Some(h) = trimmed.strip_prefix("## ") {
            let _ = write!(out, "{BOLD}{BRIGHT_CYAN}{}{RESET}", render_inline(h));
            return;
        }
        if let Some(h) = trimmed.strip_prefix("# ") {
            let _ = write!(out, "{BOLD}{MAGENTA}{}{RESET}", render_inline(h));
            return;
        }

        // Blockquotes
        if let Some(q) = trimmed.strip_prefix("> ") {
            let _ = write!(out, "{DIM}▎ {ITALIC}{}{RESET}", render_inline(q));
            return;
        }

        // Markdown tables (simple visual tint)
        if trimmed.starts_with('|') && trimmed.ends_with('|') {
            if trimmed
                .chars()
                .all(|c| matches!(c, '|' | '-' | ':' | ' '))
            {
                let _ = write!(out, "{DIM}{line}{RESET}");
            } else {
                let _ = write!(out, "{}", render_inline(line));
            }
            return;
        }

        // Unordered list items
        let indent = line.len() - trimmed.len();
        if let Some(rest) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            let pad = " ".repeat(indent);
            let _ = write!(out, "{pad}{CYAN}•{RESET} {}", render_inline(rest));
            return;
        }

        // Regular paragraph line
        let _ = write!(out, "{}", render_inline(line));
    }
}

/// Render a full Markdown string to ANSI text (for `show` / history display).
pub fn render_markdown_full(text: &str) -> String {
    let mut md = StreamingMarkdown::new();
    let mut buf = Vec::with_capacity(text.len() + 64);
    md.push(text, &mut buf);
    md.finish(&mut buf);
    String::from_utf8_lossy(&buf).into_owned()
}

/// Inline Markdown formatting: `` `code` ``, `**bold**`, `*italic*`, `[text](url)`.
fn render_inline(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let len = chars.len();
    let mut out = String::with_capacity(input.len() + 16);
    let mut i = 0;

    while i < len {
        // Inline code: `...`
        if chars[i] == '`' {
            if let Some(end) = find_char(&chars, i + 1, '`') {
                let code: String = chars[i + 1..end].iter().collect();
                out.push_str(&format!("{BG_CODE}{YELLOW} {code} {RESET}"));
                i = end + 1;
                continue;
            }
        }

        // Bold: **...**
        if i + 1 < len && chars[i] == '*' && chars[i + 1] == '*' {
            if let Some(end) = find_double(&chars, i + 2, '*') {
                let inner: String = chars[i + 2..end].iter().collect();
                out.push_str(&format!("{BOLD}{inner}{RESET}"));
                i = end + 2;
                continue;
            }
        }

        // Link: [label](url)
        if chars[i] == '[' {
            if let Some(close_br) = find_char(&chars, i + 1, ']') {
                if close_br + 1 < len && chars[close_br + 1] == '(' {
                    if let Some(close_par) = find_char(&chars, close_br + 2, ')') {
                        let label: String = chars[i + 1..close_br].iter().collect();
                        let url: String = chars[close_br + 2..close_par].iter().collect();
                        if url.starts_with("http://") || url.starts_with("https://") {
                            // OSC 8 clickable hyperlink
                            out.push_str(&format!(
                                "\x1b]8;;{url}\x1b\\{BLUE}{label}{RESET}\x1b]8;;\x1b\\"
                            ));
                            i = close_par + 1;
                            continue;
                        }
                    }
                }
            }
        }

        // Italic: *...* (not preceded/followed by space)
        if chars[i] == '*' && i + 1 < len && !chars[i + 1].is_whitespace() {
            if let Some(end) = find_char(&chars, i + 1, '*') {
                if end > i + 1 && !chars[end - 1].is_whitespace() {
                    let inner: String = chars[i + 1..end].iter().collect();
                    out.push_str(&format!("{ITALIC}{inner}{RESET}"));
                    i = end + 1;
                    continue;
                }
            }
        }

        out.push(chars[i]);
        i += 1;
    }

    out
}

fn normalize_code_lang(raw: &str) -> String {
    if raw.contains("code_stdout") {
        return "output".to_string();
    }
    raw.split('?').next().unwrap_or(raw).trim().to_string()
}

fn find_char(chars: &[char], start: usize, target: char) -> Option<usize> {
    (start..chars.len()).find(|&idx| chars[idx] == target)
}

fn find_double(chars: &[char], start: usize, target: char) -> Option<usize> {
    if start + 1 >= chars.len() {
        return None;
    }
    (start..chars.len() - 1).find(|&idx| chars[idx] == target && chars[idx + 1] == target)
}
