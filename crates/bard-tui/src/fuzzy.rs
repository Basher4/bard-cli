use chrono::{DateTime, Datelike, Local, Utc};
use std::path::PathBuf;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// Result of a fuzzy match with a score (higher is better) and matched
/// character indices (0-based char indices into `candidate`).
#[derive(Debug, Clone)]
pub struct FuzzyMatch {
    pub score: i32,
    pub indices: Vec<usize>,
}

/// Fast, dependency-free fuzzy matcher (subsequence match with word-boundary,
/// prefix, and consecutive-run bonuses).
pub fn fuzzy_match(query: &str, candidate: &str) -> Option<FuzzyMatch> {
    let q = query.trim();
    if q.is_empty() {
        return Some(FuzzyMatch {
            score: 0,
            indices: Vec::new(),
        });
    }

    let q_chars: Vec<char> = q.chars().map(|c| c.to_ascii_lowercase()).collect();
    let c_chars: Vec<char> = candidate.chars().collect();
    let c_lower: Vec<char> = c_chars.iter().map(|c| c.to_ascii_lowercase()).collect();

    let mut qi = 0;
    let mut indices = Vec::with_capacity(q_chars.len());
    let mut score: i32 = 0;
    let mut prev_match: Option<usize> = None;

    for (ci, &ch) in c_lower.iter().enumerate() {
        if qi < q_chars.len() && ch == q_chars[qi] {
            indices.push(ci);
            score += 10;

            if ci == 0 {
                score += 20;
            } else {
                let prev = c_chars[ci - 1];
                if prev.is_whitespace() || matches!(prev, '/' | '_' | '-' | '.' | ':') {
                    score += 14;
                } else if prev.is_lowercase() && c_chars[ci].is_uppercase() {
                    score += 12;
                }
            }

            if let Some(pm) = prev_match {
                if pm + 1 == ci {
                    score += 15;
                } else {
                    score -= ((ci - pm - 1) as i32).min(10);
                }
            }

            prev_match = Some(ci);
            qi += 1;
        }
    }

    if qi == q_chars.len() {
        // Prefer shorter candidates on ties.
        score -= (c_chars.len() as i32) / 4;
        Some(FuzzyMatch { score, indices })
    } else {
        None
    }
}

/// Strip ANSI escape sequences and C0/C1 control characters (preserving `\n`
/// and expanding `\t` to 4 spaces) so untrusted model output or conversation
/// titles can never inject terminal escapes or corrupt layout.
pub fn sanitize_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    // CSI sequence: consume until final byte 0x40..=0x7E
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    // OSC sequence: consume until BEL or ST (`ESC \`)
                    let mut prev_esc = false;
                    for c in chars.by_ref() {
                        if c == '\x07' || (prev_esc && c == '\\') {
                            break;
                        }
                        prev_esc = c == '\x1b';
                    }
                }
                Some(_) => {
                    chars.next();
                }
                None => {}
            }
            continue;
        }

        match ch {
            '\n' => out.push('\n'),
            '\r' => {}
            '\t' => out.push_str("    "),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Sanitize and collapse newlines into single spaces for titles/single-line labels.
pub fn sanitize_single_line(input: &str) -> String {
    sanitize_text(input)
        .replace('\n', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Truncate a string to fit within `max_width` display columns, appending `ellipsis`.
pub fn truncate_end(text: &str, max_width: usize, ellipsis: &str) -> String {
    if max_width == 0 {
        return String::new();
    }
    if text.width() <= max_width {
        return text.to_string();
    }
    let ell_w = ellipsis.width();
    if ell_w >= max_width {
        return ellipsis.chars().take(max_width).collect();
    }
    let budget = max_width - ell_w;
    let mut out = String::new();
    let mut used = 0;
    for g in text.graphemes(true) {
        let w = g.width();
        if used + w > budget {
            break;
        }
        out.push_str(g);
        used += w;
    }
    out.push_str(ellipsis);
    out
}

/// Middle-ellipsis truncation for titles in tight headers.
pub fn truncate_middle(text: &str, max_width: usize, ellipsis: &str) -> String {
    if max_width == 0 {
        return String::new();
    }
    if text.width() <= max_width {
        return text.to_string();
    }
    let ell_w = ellipsis.width();
    if max_width <= ell_w + 2 {
        return truncate_end(text, max_width, ellipsis);
    }
    let budget = max_width - ell_w;
    let left_budget = (budget + 1) / 2;
    let right_budget = budget - left_budget;

    let graphemes: Vec<&str> = text.graphemes(true).collect();
    let mut left = String::new();
    let mut lw = 0;
    for &g in &graphemes {
        let w = g.width();
        if lw + w > left_budget {
            break;
        }
        left.push_str(g);
        lw += w;
    }

    let mut right_parts = Vec::new();
    let mut rw = 0;
    for &g in graphemes.iter().rev() {
        let w = g.width();
        if rw + w > right_budget {
            break;
        }
        right_parts.push(g);
        rw += w;
    }
    right_parts.reverse();
    let right: String = right_parts.into_iter().collect();

    format!("{left}{ellipsis}{right}")
}

/// Format a Unix timestamp (seconds) into concise relative time:
/// `now`, `2m`, `3h`, `Tue`, `Nov 28`, `2025-11-28`.
pub fn format_relative_time(ts: Option<i64>) -> String {
    let Some(ts) = ts else {
        return String::new();
    };
    let Some(dt_utc) = DateTime::<Utc>::from_timestamp(ts, 0) else {
        return String::new();
    };
    let dt: DateTime<Local> = dt_utc.into();
    let now = Local::now();
    let diff = now.signed_duration_since(dt);

    if diff.num_seconds() < 60 {
        "now".to_string()
    } else if diff.num_minutes() < 60 {
        format!("{}m", diff.num_minutes())
    } else if diff.num_hours() < 24 {
        format!("{}h", diff.num_hours())
    } else if diff.num_days() < 7 {
        dt.format("%a").to_string()
    } else if dt.year() == now.year() {
        dt.format("%b %e").to_string().replace("  ", " ")
    } else {
        dt.format("%Y-%m-%d").to_string()
    }
}

pub fn format_elapsed(secs: u64) -> String {
    if secs < 60 {
        format!("{secs}s")
    } else {
        format!("{}m {:02}s", secs / 60, secs % 60)
    }
}

pub fn format_bytes_short(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1}G", b / GB)
    } else if b >= MB {
        format!("{:.1}M", b / MB)
    } else if b >= KB {
        format!("{:.1}K", b / KB)
    } else {
        format!("{bytes}B")
    }
}

pub fn expand_tilde(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(rest);
        }
    } else if path == "~" {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home);
        }
    }
    PathBuf::from(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_matches_with_indices() {
        let m = fuzzy_match("mdl", "Model Picker").unwrap();
        assert_eq!(m.indices, vec![0, 2, 4]);
        assert!(fuzzy_match("xyz", "Model Picker").is_none());
    }

    #[test]
    fn sanitizes_ansi_and_control_chars() {
        let raw = "\x1b[31mhello\x1b[0m\t\x07world\x1b]0;evil\x07!";
        assert_eq!(sanitize_text(raw), "hello    world!");
    }

    #[test]
    fn truncates_cjk_safely() {
        let s = truncate_end("你好世界Rust", 7, "…");
        assert!(s.width() <= 7);
        assert!(s.ends_with('…'));
    }
}
