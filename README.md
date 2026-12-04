# bard-cli

Fast, lightweight Rust CLI for using **Google Gemini Web** (`gemini.google.com`) directly from your terminal.

## Features

- **Zero-hassle Browser Auth**: Automatically imports Google session cookies from your logged-in browser (Orca Browser, Firefox, Chrome, Brave, or Chromium) — or accepts manual cookies / environment variables (`BARD_COOKIE`, `BARD_1PSID` + `BARD_1PSIDTS`). Credentials are stored with `0600` permissions in `~/.config/bard-cli/credentials.json` and automatically update rotated cookies.
- **One-Shot Prompts & Unix Piping**: Ask questions directly from the shell or pipe `stdin` as context. Automatically switches between rich streaming Markdown (TTY) and clean plain text (piped), plus explicit `--raw` and `--json` modes.
- **Lightweight Scrolling REPL**: Interactive multi-turn chat (`bard-cli` or `bard-cli chat`) with persistent readline history, multi-line input (`\` or `/ml`), live Markdown rendering, and slash commands (`/model`, `/thinking`, `/attach`, `/thoughts`, `/temp`, `/gem`, `/copy`, `/rename`, `/history`, `/export`, `/new`).
- **Dynamic Model & Thinking-Level Discovery**: Queries your account's live model catalog (`bard-cli models`) and supports per-request model (`-m auto|hydrogen|neon|carbon|<hex-id>`) and reasoning depth (`-t low|medium|high`) selection, plus optional dimmed thinking traces (`--show-thoughts`).
- **Full Gemini Web Conversation Sync**: Continue your last chat (`-c`), resume any chat by ID (`--id` / `bard-cli chat <cid>`), list (`list`), server-side full-text search (`search`), view (`show`), rename (`rename`), pin/unpin (`pin`/`unpin`), export to Markdown (`export`), delete (`delete`), or use ephemeral mode (`--temp`).
- **File & Image Attachments**: Upload local files, code, PDFs, or images via `-f/--file` (repeatable) and download generated images (`--save-images <dir>`).
- **Gems & Saved Memories**: List and chat with custom/system Gems (`bard-cli gems`, `--gem <name>`) and manage Gemini Saved Info / Memories (`bard-cli memories list|add|delete`).
- **Modular Presentation Layer**: Clean separation between `bard-core` (protocol/auth/streaming), `bard-ui` (`Presenter` trait + pluggable Terminal, Plain, JSON, and REPL frontends), and `bard-cli` (thin CLI dispatcher) so alternative frontends (e.g. a full-screen TUI or GUI) can be plugged in easily.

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

# 5. Interactive scrolling REPL
bard-cli
bard-cli chat -c
bard-cli chat c_0123456789abcdef
```

## Architecture

```text
crates/
├── bard-core/   # Protocol, auth, browser cookie import, streaming StreamGenerate & batchexecute client
├── bard-ui/     # Modular presentation layer: Presenter trait, Terminal/Plain/JSON presenters, Markdown renderer, REPL
└── bard-cli/    # Thin clap CLI binary wiring bard-core to any Presenter/Frontend
```

To plug in a new frontend (for example, a `ratatui` TUI), implement `bard_ui::Presenter` (and optionally a custom interactive loop consuming `bard_core::GeminiClient` and `StreamEvent`).
