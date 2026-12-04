use crate::fuzzy::sanitize_text;
use crate::theme::Theme;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// Structured Markdown block representation (shared intermediate form for TUI blocks).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MdBlock {
    Heading {
        level: u8,
        text: String,
    },
    Paragraph(String),
    ListItem {
        indent: usize,
        marker: String,
        text: String,
    },
    Blockquote(String),
    Rule,
    Table {
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    Code {
        lang: Option<String>,
        body: String,
        closed: bool,
    },
}

/// Parse a full markdown document (or streaming prefix) into ordered `MdBlock`s.
/// Unclosed fenced code blocks are emitted immediately as `MdBlock::Code { closed: false }`
/// so streaming code never flickers between prose and code styling.
pub fn parse_markdown_blocks(raw: &str) -> Vec<MdBlock> {
    let clean = sanitize_text(raw);
    let lines: Vec<&str> = clean.split('\n').collect();
    let mut blocks = Vec::new();
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // Fenced code block (``` or ~~~)
        if let Some((fence_char, fence_len, rest)) = detect_fence_open(trimmed) {
            let lang = normalize_code_lang(rest);
            let mut body_lines = Vec::new();
            i += 1;
            let mut closed = false;
            while i < lines.len() {
                let candidate = lines[i].trim();
                if is_fence_close(candidate, fence_char, fence_len) {
                    closed = true;
                    i += 1;
                    break;
                }
                body_lines.push(lines[i]);
                i += 1;
            }
            blocks.push(MdBlock::Code {
                lang: if lang.is_empty() { None } else { Some(lang) },
                body: body_lines.join("\n"),
                closed,
            });
            continue;
        }

        // Horizontal rule
        if is_horizontal_rule(trimmed) {
            blocks.push(MdBlock::Rule);
            i += 1;
            continue;
        }

        // ATX Heading
        if let Some((level, text)) = parse_heading(trimmed) {
            blocks.push(MdBlock::Heading {
                level,
                text: text.to_string(),
            });
            i += 1;
            continue;
        }

        // Markdown table (header | sep | rows...)
        if i + 1 < lines.len()
            && looks_like_table_row(trimmed)
            && is_table_separator(lines[i + 1].trim())
        {
            let headers = split_table_row(trimmed);
            i += 2;
            let mut rows = Vec::new();
            while i < lines.len() {
                let t = lines[i].trim();
                if t.is_empty() || !looks_like_table_row(t) {
                    break;
                }
                rows.push(split_table_row(t));
                i += 1;
            }
            blocks.push(MdBlock::Table { headers, rows });
            continue;
        }

        // Blockquote (merge consecutive `>` lines)
        if trimmed.starts_with('>') {
            let mut quote_lines = Vec::new();
            while i < lines.len() {
                let t = lines[i].trim_start();
                if let Some(rest) = t.strip_prefix('>') {
                    quote_lines.push(rest.strip_prefix(' ').unwrap_or(rest));
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MdBlock::Blockquote(quote_lines.join("\n")));
            continue;
        }

        // List item (unordered or ordered)
        if let Some((indent, marker, first_text)) = parse_list_item(line) {
            let mut item_text = first_text.to_string();
            i += 1;
            // Attach indented continuation lines that aren't new blocks
            while i < lines.len() {
                let next = lines[i];
                let nt = next.trim();
                if nt.is_empty()
                    || detect_fence_open(nt).is_some()
                    || parse_heading(nt).is_some()
                    || parse_list_item(next).is_some()
                    || nt.starts_with('>')
                    || is_horizontal_rule(nt)
                {
                    break;
                }
                let next_indent = next.chars().take_while(|c| *c == ' ').count();
                if next_indent >= indent + 2 {
                    item_text.push(' ');
                    item_text.push_str(nt);
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MdBlock::ListItem {
                indent,
                marker,
                text: item_text,
            });
            continue;
        }

        // Paragraph: consume until blank line or next block opener
        let mut para_lines = vec![trimmed];
        i += 1;
        while i < lines.len() {
            let next = lines[i];
            let nt = next.trim();
            if nt.is_empty()
                || detect_fence_open(nt).is_some()
                || parse_heading(nt).is_some()
                || parse_list_item(next).is_some()
                || nt.starts_with('>')
                || is_horizontal_rule(nt)
                || (i + 1 < lines.len()
                    && looks_like_table_row(nt)
                    && is_table_separator(lines[i + 1].trim()))
            {
                break;
            }
            para_lines.push(nt);
            i += 1;
        }
        blocks.push(MdBlock::Paragraph(para_lines.join(" ")));
    }

    blocks
}

fn detect_fence_open(trimmed: &str) -> Option<(char, usize, &str)> {
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|&c| c == first).count();
    if count < 3 {
        return None;
    }
    Some((first, count, trimmed[count..].trim()))
}

fn is_fence_close(trimmed: &str, ch: char, min_len: usize) -> bool {
    let count = trimmed.chars().take_while(|&c| c == ch).count();
    count >= min_len && trimmed[count..].trim().is_empty()
}

fn normalize_code_lang(raw: &str) -> String {
    let first = raw.split_whitespace().next().unwrap_or("");
    let cleaned = first.split('?').next().unwrap_or(first);
    match cleaned {
        "code_stdout" | "stdout" => "output".to_string(),
        "code_stderr" | "stderr" => "stderr".to_string(),
        other => other.to_string(),
    }
}

fn is_horizontal_rule(trimmed: &str) -> bool {
    if trimmed.len() < 3 {
        return false;
    }
    let chars: Vec<char> = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    if chars.len() < 3 {
        return false;
    }
    let first = chars[0];
    matches!(first, '-' | '*' | '_') && chars.iter().all(|&c| c == first)
}

fn parse_heading(trimmed: &str) -> Option<(u8, &str)> {
    let level = trimmed.chars().take_while(|&c| c == '#').count();
    if (1..=6).contains(&level) {
        let rest = &trimmed[level..];
        if let Some(text) = rest.strip_prefix(' ') {
            return Some((level as u8, text.trim()));
        }
    }
    None
}

fn parse_list_item(line: &str) -> Option<(usize, String, &str)> {
    let indent = line.chars().take_while(|&c| c == ' ').count();
    let rest = &line[indent..];
    if let Some(after) = rest
        .strip_prefix("- ")
        .or_else(|| rest.strip_prefix("* "))
        .or_else(|| rest.strip_prefix("+ "))
    {
        return Some((indent, "•".to_string(), after.trim()));
    }
    let digits_len = rest.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits_len > 0 && digits_len <= 4 {
        let after_digits = &rest[digits_len..];
        if let Some(after) = after_digits
            .strip_prefix(". ")
            .or_else(|| after_digits.strip_prefix(") "))
        {
            let marker = format!("{}.", &rest[..digits_len]);
            return Some((indent, marker, after.trim()));
        }
    }
    None
}

fn looks_like_table_row(trimmed: &str) -> bool {
    trimmed.contains('|') && trimmed.len() >= 3
}

fn is_table_separator(trimmed: &str) -> bool {
    if !trimmed.contains('|') || !trimmed.contains('-') {
        return false;
    }
    trimmed
        .chars()
        .all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
}

fn split_table_row(trimmed: &str) -> Vec<String> {
    let s = trimmed.trim().trim_matches('|');
    s.split('|').map(|cell| cell.trim().to_string()).collect()
}

/// Styled inline spans parsed from markdown text (`**bold**`, `*italic*`, `` `code` ``, `[label](url)`).
pub fn parse_inline_spans(text: &str, base: Style, theme: &Theme) -> Vec<Span<'static>> {
    let mut spans: Vec<Span<'static>> = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let mut buf = String::new();
    let mut i = 0;

    let flush = |buf: &mut String, spans: &mut Vec<Span<'static>>, style: Style| {
        if !buf.is_empty() {
            spans.push(Span::styled(std::mem::take(buf), style));
        }
    };

    while i < n {
        // Inline code: `...`
        if chars[i] == '`' {
            if let Some(end) = ((i + 1)..n).find(|&j| chars[j] == '`') {
                flush(&mut buf, &mut spans, base);
                let code: String = chars[i + 1..end].iter().collect();
                spans.push(Span::styled(code, theme.code_inline));
                i = end + 1;
                continue;
            }
        }

        // Bold: **...**
        if i + 1 < n && chars[i] == '*' && chars[i + 1] == '*' {
            if let Some(end) = ((i + 2)..n.saturating_sub(1))
                .find(|&j| chars[j] == '*' && chars[j + 1] == '*')
            {
                flush(&mut buf, &mut spans, base);
                let inner: String = chars[i + 2..end].iter().collect();
                spans.push(Span::styled(inner, base.add_modifier(Modifier::BOLD)));
                i = end + 2;
                continue;
            }
        }

        // Italic: *...*
        if chars[i] == '*' && (i + 1 < n && chars[i + 1] != ' ' && chars[i + 1] != '*') {
            if let Some(end) = ((i + 1)..n).find(|&j| chars[j] == '*' && chars[j - 1] != ' ') {
                flush(&mut buf, &mut spans, base);
                let inner: String = chars[i + 1..end].iter().collect();
                spans.push(Span::styled(inner, base.add_modifier(Modifier::ITALIC)));
                i = end + 1;
                continue;
            }
        }

        // Link: [label](url)
        if chars[i] == '[' {
            if let Some(close_bracket) = ((i + 1)..n).find(|&j| chars[j] == ']') {
                if close_bracket + 1 < n && chars[close_bracket + 1] == '(' {
                    if let Some(close_paren) = ((close_bracket + 2)..n).find(|&j| chars[j] == ')') {
                        flush(&mut buf, &mut spans, base);
                        let label: String = chars[i + 1..close_bracket].iter().collect();
                        spans.push(Span::styled(label, theme.link));
                        i = close_paren + 1;
                        continue;
                    }
                }
            }
        }

        buf.push(chars[i]);
        i += 1;
    }

    flush(&mut buf, &mut spans, base);
    if spans.is_empty() {
        spans.push(Span::styled(String::new(), base));
    }
    spans
}

/// Word/grapheme-aware wrapper for styled spans with separate first-line and
/// continuation-line prefixes (supports hanging indents for lists, quotes, user bars).
pub fn wrap_styled_spans(
    spans: &[Span<'static>],
    max_content_width: usize,
    first_prefix: Vec<Span<'static>>,
    cont_prefix: Vec<Span<'static>>,
) -> (Vec<Line<'static>>, Vec<String>) {
    let width = max_content_width.max(8);

    // Flatten into styled tokens split by whitespace vs non-whitespace words
    let mut tokens: Vec<(String, Style, bool)> = Vec::new();
    for sp in spans {
        let mut cur = String::new();
        let mut cur_ws: Option<bool> = None;
        for g in sp.content.graphemes(true) {
            let is_ws = g.chars().all(|c| c.is_whitespace());
            if cur_ws == Some(is_ws) {
                cur.push_str(g);
            } else {
                if !cur.is_empty() {
                    tokens.push((std::mem::take(&mut cur), sp.style, cur_ws.unwrap_or(false)));
                }
                cur.push_str(g);
                cur_ws = Some(is_ws);
            }
        }
        if !cur.is_empty() {
            tokens.push((cur, sp.style, cur_ws.unwrap_or(false)));
        }
    }

    let mut out_lines: Vec<Line<'static>> = Vec::new();
    let mut out_plain: Vec<String> = Vec::new();

    let mut cur_spans: Vec<Span<'static>> = first_prefix.clone();
    let mut cur_plain = spans_plain(&first_prefix);
    let mut cur_w: usize = 0;

    let push_line = |out_lines: &mut Vec<Line<'static>>,
                     out_plain: &mut Vec<String>,
                     cur_spans: &mut Vec<Span<'static>>,
                     cur_plain: &mut String,
                     cur_w: &mut usize,
                     cont_prefix: &[Span<'static>]| {
        out_lines.push(Line::from(std::mem::take(cur_spans)));
        out_plain.push(std::mem::take(cur_plain));
        *cur_spans = cont_prefix.to_vec();
        *cur_plain = spans_plain(cont_prefix);
        *cur_w = 0;
    };

    for (tok, style, is_ws) in tokens {
        let tw = tok.width();
        if is_ws {
            if cur_w == 0 {
                continue;
            }
            if cur_w + tw <= width {
                cur_spans.push(Span::styled(tok.clone(), style));
                cur_plain.push_str(&tok);
                cur_w += tw;
            } else {
                push_line(
                    &mut out_lines,
                    &mut out_plain,
                    &mut cur_spans,
                    &mut cur_plain,
                    &mut cur_w,
                    &cont_prefix,
                );
            }
            continue;
        }

        if cur_w > 0 && cur_w + tw > width {
            push_line(
                &mut out_lines,
                &mut out_plain,
                &mut cur_spans,
                &mut cur_plain,
                &mut cur_w,
                &cont_prefix,
            );
        }

        if tw <= width {
            cur_spans.push(Span::styled(tok.clone(), style));
            cur_plain.push_str(&tok);
            cur_w += tw;
        } else {
            // Hard-wrap an overlong word/URL/CJK sequence on grapheme boundaries.
            let mut chunk = String::new();
            let mut cw = 0;
            for g in tok.graphemes(true) {
                let gw = g.width();
                if cur_w + cw + gw > width && (cur_w + cw) > 0 {
                    if !chunk.is_empty() {
                        cur_plain.push_str(&chunk);
                        cur_spans.push(Span::styled(std::mem::take(&mut chunk), style));
                    }
                    push_line(
                        &mut out_lines,
                        &mut out_plain,
                        &mut cur_spans,
                        &mut cur_plain,
                        &mut cur_w,
                        &cont_prefix,
                    );
                    cw = 0;
                }
                chunk.push_str(g);
                cw += gw;
            }
            if !chunk.is_empty() {
                cur_plain.push_str(&chunk);
                cur_spans.push(Span::styled(chunk, style));
                cur_w += cw;
            }
        }
    }

    if out_lines.is_empty() || cur_w > 0 {
        out_lines.push(Line::from(cur_spans));
        out_plain.push(cur_plain);
    }

    (out_lines, out_plain)
}

/// Wrap plain text preserving explicit newlines, with prefixes.
pub fn wrap_plain_lines(
    text: &str,
    style: Style,
    max_content_width: usize,
    first_prefix: Vec<Span<'static>>,
    cont_prefix: Vec<Span<'static>>,
) -> (Vec<Line<'static>>, Vec<String>) {
    let mut lines = Vec::new();
    let mut plain = Vec::new();
    let clean = sanitize_text(text);
    for (idx, raw_line) in clean.split('\n').enumerate() {
        let fp = if idx == 0 {
            first_prefix.clone()
        } else {
            cont_prefix.clone()
        };
        if raw_line.is_empty() {
            plain.push(spans_plain(&fp));
            lines.push(Line::from(fp));
        } else {
            let (mut ls, mut ps) = wrap_styled_spans(
                &[Span::styled(raw_line.to_string(), style)],
                max_content_width,
                fp,
                cont_prefix.clone(),
            );
            lines.append(&mut ls);
            plain.append(&mut ps);
        }
    }
    if lines.is_empty() {
        plain.push(spans_plain(&first_prefix));
        lines.push(Line::from(first_prefix));
    }
    (lines, plain)
}

pub fn spans_plain(spans: &[Span<'_>]) -> String {
    let mut s = String::new();
    for sp in spans {
        s.push_str(&sp.content);
    }
    s
}

/// Lightweight, dependency-free syntax tinting for code block lines:
/// comments (muted italic), strings (emerald/green), keywords (magenta/violet),
/// and numeric literals (amber/yellow).
pub fn highlight_code_line(line: &str, lang: Option<&str>, theme: &Theme) -> Vec<Span<'static>> {
    let lang_l = lang.unwrap_or("").to_ascii_lowercase();
    let hash_comment = matches!(
        lang_l.as_str(),
        "py" | "python" | "sh" | "bash" | "zsh" | "yaml" | "yml" | "toml" | "rb" | "ruby" | "r" | "nix"
    );
    let dash_comment = matches!(lang_l.as_str(), "sql" | "lua" | "hs" | "haskell");

    let chars: Vec<char> = line.chars().collect();
    let n = chars.len();
    let mut spans = Vec::new();
    let mut buf = String::new();
    let mut i = 0;

    let flush = |buf: &mut String, spans: &mut Vec<Span<'static>>, style: Style| {
        if !buf.is_empty() {
            spans.push(Span::styled(std::mem::take(buf), style));
        }
    };

    while i < n {
        // Line comments: `//`, `#`, `--`
        if (i + 1 < n && chars[i] == '/' && chars[i + 1] == '/')
            || (hash_comment && chars[i] == '#')
            || (dash_comment && i + 1 < n && chars[i] == '-' && chars[i + 1] == '-')
        {
            flush(&mut buf, &mut spans, theme.fg);
            let rest: String = chars[i..].iter().collect();
            spans.push(Span::styled(rest, theme.code_comment));
            return spans;
        }

        // String literals `"..."` or `'...'`
        if chars[i] == '"' || (chars[i] == '\'' && !matches!(lang_l.as_str(), "rs" | "rust")) {
            let quote = chars[i];
            flush(&mut buf, &mut spans, theme.fg);
            let mut s = String::new();
            s.push(quote);
            i += 1;
            while i < n {
                s.push(chars[i]);
                if chars[i] == '\\' && i + 1 < n {
                    i += 1;
                    s.push(chars[i]);
                } else if chars[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            spans.push(Span::styled(s, theme.code_string));
            continue;
        }

        // Identifiers & keywords
        if chars[i].is_ascii_alphabetic() || chars[i] == '_' {
            let start = i;
            while i < n && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            if is_code_keyword(&word) {
                flush(&mut buf, &mut spans, theme.fg);
                spans.push(Span::styled(word, theme.code_keyword));
            } else {
                buf.push_str(&word);
            }
            continue;
        }

        // Numeric literals (not immediately preceded by identifier char)
        if chars[i].is_ascii_digit()
            && (buf.is_empty()
                || !buf
                    .chars()
                    .next_back()
                    .map(|c| c.is_ascii_alphanumeric() || c == '_')
                    .unwrap_or(false))
        {
            flush(&mut buf, &mut spans, theme.fg);
            let start = i;
            while i < n
                && (chars[i].is_ascii_hexdigit()
                    || matches!(chars[i], '.' | '_' | 'x' | 'X' | 'b' | 'o'))
            {
                i += 1;
            }
            let num: String = chars[start..i].iter().collect();
            spans.push(Span::styled(num, theme.code_number));
            continue;
        }

        buf.push(chars[i]);
        i += 1;
    }

    flush(&mut buf, &mut spans, theme.fg);
    if spans.is_empty() {
        spans.push(Span::styled(String::new(), theme.fg));
    }
    spans
}

fn is_code_keyword(word: &str) -> bool {
    matches!(
        word,
        "fn" | "let" | "mut" | "pub" | "struct" | "enum" | "impl" | "trait" | "use" | "mod"
            | "match" | "if" | "else" | "for" | "while" | "loop" | "return" | "break" | "continue"
            | "async" | "await" | "move" | "ref" | "where" | "type" | "const" | "static" | "unsafe"
            | "crate" | "self" | "Self" | "super" | "in" | "as" | "dyn"
            | "def" | "class" | "import" | "from" | "with" | "try" | "except" | "finally" | "raise"
            | "yield" | "lambda" | "pass" | "elif" | "not" | "and" | "or" | "is"
            | "function" | "var" | "export" | "default" | "new" | "switch" | "case" | "throw"
            | "catch" | "interface" | "extends" | "implements" | "package" | "func" | "go"
            | "defer" | "chan" | "select" | "range"
            | "SELECT" | "FROM" | "WHERE" | "JOIN" | "INSERT" | "UPDATE" | "DELETE" | "CREATE"
            | "true" | "false" | "null" | "nil" | "None" | "True" | "False" | "Some" | "Ok" | "Err"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_unclosed_code_fence_immediately() {
        let blocks = parse_markdown_blocks("Intro\n\n```rust\nfn main() {");
        assert_eq!(blocks.len(), 2);
        match &blocks[1] {
            MdBlock::Code { lang, body, closed } => {
                assert_eq!(lang.as_deref(), Some("rust"));
                assert_eq!(body, "fn main() {");
                assert!(!closed);
            }
            other => panic!("expected code block, got {other:?}"),
        }
    }

    #[test]
    fn wraps_cjk_without_splitting_graphemes() {
        let theme = Theme::ansi();
        let spans = parse_inline_spans("你好世界Rust语言测试", theme.fg, &theme);
        let (lines, plain) = wrap_styled_spans(&spans, 8, vec![], vec![]);
        assert!(lines.len() >= 2);
        for p in &plain {
            assert!(p.width() <= 8, "line too wide: {p:?}");
        }
    }

    #[test]
    fn highlights_code_keywords_strings_comments_and_numbers() {
        let theme = Theme::ansi();
        let spans = highlight_code_line("let x = \"hi\" + 42; // note", Some("rust"), &theme);
        assert!(spans
            .iter()
            .any(|s| s.content == "let" && s.style == theme.code_keyword));
        assert!(spans
            .iter()
            .any(|s| s.content == "\"hi\"" && s.style == theme.code_string));
        assert!(spans
            .iter()
            .any(|s| s.content == "42" && s.style == theme.code_number));
        assert!(spans
            .iter()
            .any(|s| s.content == "// note" && s.style == theme.code_comment));
    }
}
