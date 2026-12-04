# bard-cli

Fast, lightweight Rust CLI for using **Google Gemini Web** (`gemini.google.com`) directly from your terminal.

## Features

- **Zero-hassle Browser Auth**: Automatically imports Google session cookies from your logged-in browser (Orca Browser, Firefox, Chrome, Brave, or Chromium) — or accepts manual cookies / environment variables (`BARD_COOKIE`, `BARD_1PSID` + `BARD_1PSIDTS`). Credentials are stored with `0600` permissions in `~/.config/bard-cli/credentials.json` and automatically update rotated cookies.
- **One-Shot Prompts & Unix Piping**: Ask questions directly from the shell or pipe `stdin` as context. Automatically switches between rich streaming Markdown (TTY) and clean plain text (piped), plus explicit `--raw` and `--json` modes.
- **Full-Screen TUI (`bard-cli` / `bard-cli tui`)**: Crisp, keyboard-first `ratatui` interface with responsive wide/medium/narrow breakpoints, collapsible Pinned & Recent conversations sidebar, inline collapsible thinking traces, numbered code fences, multi-line soft-wrapping composer (`Shift+Enter`/`Ctrl+J` newline, `/` command popup, `@` file-path attachment chips, `$EDITOR` via `Ctrl+G`, follow-up queueing while streaming), and floating overlays (Command Palette `Ctrl+P`, Model & Thinking picker `Ctrl+T`, Server-side Search `Ctrl+F` with preview, Gems, Memories, File Attach, Account quota, Help `F1`/`?`).
- **Lightweight Scrolling REPL (`--repl`)**: Minimal scrolling multi-turn chat (`bard-cli --repl` or `bard-cli config set frontend repl`) with persistent readline history, multi-line input (`\` or `/ml`), live Markdown rendering, and slash commands.
- **Dynamic Model & Thinking-Level Discovery**: Queries your account's live model catalog (`bard-cli models`) and supports per-request model (`-m auto|hydrogen|neon|carbon|<hex-id>`) and reasoning depth (`-t low|medium|high`) selection, plus optional dimmed thinking traces (`--show-thoughts`).
- **Full Gemini Web Conversation Sync**: Continue your last chat (`-c`), resume any chat by ID (`--id` / `bard-cli chat <cid>`), list (`list`), server-side full-text search (`search`), view (`show`), rename (`rename`), pin/unpin (`pin`/`unpin`), export to Markdown (`export`), delete (`delete`), or use ephemeral mode (`--temp`).
- **File & Image Attachments**: Upload local files, code, PDFs, or images via `-f/--file` (repeatable) or `@path` in the TUI and download generated images (`--save-images <dir>`).
- **Gems & Saved Memories**: List and chat with custom/system Gems (`bard-cli gems`, `--gem <name>`) and manage Gemini Saved Info / Memories (`bard-cli memories list|add|delete`).
- **Modular Presentation Layer**: Clean separation between `bard-core` (protocol/auth/streaming), `bard-ui` (`Presenter` trait + Terminal, Plain, JSON, and REPL frontends), `bard-tui` (optional full-screen `ratatui` frontend — omit via `--no-default-features` for a slim REPL-only build), and `bard-cli` (thin CLI dispatcher).

## Build & Install

```bash
cargo build --release
# Binary is at target/release/bard-cli
# Or install into ~/.cargo/bin:
cargo install --path crates/bard-cli
```

## Quick Start

```bash
# 1. Import session cookies from your logged-in browser
bard-cli auth login
bard-cli auth status

# 2. One-shot prompts & Unix piping
bard-cli "explain epoll vs io_uring in 5 bullets"
git diff | bard-cli "write a concise conventional commit message"
bard-cli -m carbon -f error.png -f app.log "what is causing this crash?"
bard-cli --temp -m auto "quick one-off question"
bard-cli --json "list 3 Rust async runtimes"

# 3. Continue & manage Gemini Web conversations
bard-cli -c "now show a minimal Rust example"
bard-cli list -n 20
bard-cli search "ESP32"
bard-cli show c_0123456789abcdef --show-thoughts
bard-cli export c_0123456789abcdef -o chat.md
bard-cli rename c_0123456789abcdef "My New Title"
bard-cli pin c_0123456789abcdef
bard-cli delete c_0123456789abcdef

# 4. Models, Gems, Memories & Config
bard-cli models
bard-cli gems
bard-cli --gem "coding partner" "review this trait design"
bard-cli memories list
bard-cli memories add "Prefer concise Rust examples"
bard-cli config set model neon
bard-cli config set show_thoughts true

# 5. Full-screen TUI & scrolling REPL
bard-cli                           # Auto-launches TUI on capable TTYs
bard-cli tui                       # Always launch full-screen TUI
bard-cli tui -c                    # Resume last chat in TUI
bard-cli --repl                    # Force lightweight scrolling REPL
bard-cli chat c_0123456789abcdef   # Resume a specific conversation

# UI customization (`~/.config/bard-cli/config.toml` under `[ui]`)
bard-cli config set frontend auto  # auto | tui | repl
bard-cli config set theme ansi     # ansi | gemini | mono (respects NO_COLOR)
bard-cli config set icons unicode  # unicode | ascii | nerd
bard-cli config set mouse true     # true | false
```

## TUI Keybindings

| Context | Key | Action |
|---|---|---|
| Global | `Ctrl+P` | Command palette (actions + jump to conversation) |
| Global | `Ctrl+T` | Model & thinking depth picker (`←/→` thinking, `Ctrl+S` save default) |
| Global | `Ctrl+B` | Toggle & focus conversations sidebar / drawer |
| Global | `Ctrl+F` | Server-side full-text search (with `Tab` preview pane) |
| Global | `Ctrl+N` / `Ctrl+G` / `Ctrl+Y` | New chat / Edit prompt in `$EDITOR` / Copy last code block |
| Global | `Esc` | Close overlay → unqueue follow-up → stop stream → toggle focus |
| Global | `Ctrl+C` / `Ctrl+D` / `Ctrl+Z` | Stop/clear/quit / Quit (empty composer) / Suspend to shell |
| Composer | `Enter` / `Shift+Enter` (`Ctrl+J`) | Send (or queue while streaming) / Insert newline |
| Composer | `/` / `@` | Slash command popup / Inline file-path attachment |
| Transcript | `j/k`, `{/}`, `[/]`, `Enter`, `t`, `y/Y`, `/` | Scroll, jump blocks/turns, expand/collapse, toggle thoughts, copy, find |
| Sidebar | `j/k`, `Enter`, `/`, `n`, `p`, `r`, `d` | Navigate, open, filter, new, pin, inline rename, delete |

## Architecture

```text
crates/
├── bard-core/   # Protocol, auth, browser cookie import, streaming StreamGenerate & batchexecute client
├── bard-ui/     # Line-oriented presentation layer: Presenter trait, Terminal/Plain/JSON presenters, Markdown renderer, REPL
├── bard-tui/    # Full-screen ratatui TUI (optional Cargo feature `tui`, enabled by default)
└── bard-cli/    # Thin clap CLI binary wiring bard-core to TUI, REPL, or one-shot Presenters
```

Build without the TUI (`--no-default-features`) for an even smaller REPL/one-shot binary:
```bash
cargo build --release --no-default-features
```
