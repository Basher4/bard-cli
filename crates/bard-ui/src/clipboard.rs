use anyhow::{bail, Result};
use base64::Engine;
use std::io::Write;
use std::process::{Command, Stdio};

/// Copy text to the system clipboard (Wayland `wl-copy`, X11 `xclip`/`xsel`, macOS `pbcopy`, or OSC-52 fallback).
pub fn copy_to_clipboard(text: &str) -> Result<&'static str> {
    let candidates: &[(&str, &[&str])] = &[
        ("wl-copy", &[]),
        ("xclip", &["-selection", "clipboard"]),
        ("xsel", &["--clipboard", "--input"]),
        ("pbcopy", &[]),
    ];

    for (bin, args) in candidates {
        if let Ok(mut child) = Command::new(bin)
            .args(*args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                if stdin.write_all(text.as_bytes()).is_ok() {
                    drop(stdin);
                    if let Ok(status) = child.wait() {
                        if status.success() {
                            return Ok(bin);
                        }
                    }
                }
            }
        }
    }

    // Fallback: OSC-52 terminal clipboard escape sequence
    let b64 = base64::engine::general_purpose::STANDARD.encode(text.as_bytes());
    let mut stderr = std::io::stderr();
    if write!(stderr, "\x1b]52;c;{b64}\x07").is_ok() && stderr.flush().is_ok() {
        return Ok("osc52");
    }

    bail!("no clipboard utility found (install wl-copy, xclip, or xsel)")
}

/// Extract the last fenced code block from a Markdown response.
pub fn extract_last_code_block(markdown: &str) -> Option<String> {
    let mut in_block = false;
    let mut current = String::new();
    let mut last: Option<String> = None;

    for line in markdown.lines() {
        if line.trim_start().starts_with("```") {
            if !in_block {
                in_block = true;
                current.clear();
            } else {
                in_block = false;
                last = Some(current.trim_end_matches('\n').to_string());
            }
        } else if in_block {
            current.push_str(line);
            current.push('\n');
        }
    }
    last
}
