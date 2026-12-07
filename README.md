<div align="center">

# ✦ bard-cli

**Fast, lightweight Rust CLI & full-screen TUI for Google Gemini Web (`gemini.google.com`) — right from your terminal.**

No API keys. Zero browser tabs. Full conversation sync, streaming reasoning traces, file uploads, Gems, and Unix piping in a single ~6 MB binary.

<p>
  <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/Rust-2021-orange?style=flat-square&logo=rust" alt="Rust"></a>
  <a href="https://ratatui.rs/"><img src="https://img.shields.io/badge/TUI-ratatui-67d4ff?style=flat-square" alt="Built with ratatui"></a>
  <a href="https://github.com/Basher4/bard-cli/blob/master/Cargo.toml"><img src="https://img.shields.io/badge/license-MIT-50d890?style=flat-square" alt="MIT License"></a>
  <img src="https://img.shields.io/badge/platform-Linux%20%7C%20macOS-bd93f9?style=flat-square" alt="Platform">
</p>

<p>
  <a href="#-gallery">Screenshots</a> ·
  <a href="#-highlights">Highlights</a> ·
  <a href="#-installation">Installation</a> ·
  <a href="#-quick-start">Quick Start</a> ·
  <a href="#-customization--themes">Themes</a> ·
  <a href="#-keybindings">Keybindings</a> ·
  <a href="#-architecture">Architecture</a>
</p>

<br />

<img src="assets/demo.gif" alt="bard-cli interactive TUI demo showing live streaming thoughts, Rust syntax highlighting, model switching, and fuzzy command palette" width="900" />

</div>

---

## ✨ Highlights

<table>
  <tr>
    <td width="50%" valign="top">
      <h3>🖥️ Full-Screen <code>ratatui</code> TUI</h3>
      Keyboard-first interface with responsive wide/medium/narrow layouts, collapsible <strong>Pinned &amp; Recent</strong> sidebar, inline collapsible thinking traces, numbered syntax-highlighted code blocks, multi-line composer with <code>/</code> slash popup &amp; <code>@</code> file chips, and instant floating overlays.
    </td>
    <td width="50%" valign="top">
      <h3>⚡ Unix-Native CLI &amp; Piping</h3>
      Fire off one-shot prompts or pipe <code>stdin</code> straight from <code>git diff</code>, logs, or scripts. Automatically switches between rich streaming Markdown (TTY) and clean plain text (piped), plus explicit <code>--raw</code>, <code>--json</code>, and <code>--copy</code> modes.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>🔑 Zero-Friction Browser Auth</h3>
      One command (<code>bard-cli auth login</code>) imports your active Google session from <strong>Firefox, Chrome, Brave, Chromium, or Orca Browser</strong> (with multi-profile &amp; keyring support). Credentials are saved with <code>0600</code> permissions and refreshed automatically via Google <code>RotateCookies</code>.
    </td>
    <td width="50%" valign="top">
      <h3>🧠 Live Models &amp; Thinking Depth</h3>
      Dynamically discovers every model on your account (<code>bard-cli models</code>) and lets you pick model (<code>-m auto|hydrogen|neon|carbon</code>) and reasoning intensity (<code>-t low|medium|high</code>) per request or live inside the TUI with <code>Ctrl+T</code>.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>☁️ Full Gemini Web Sync</h3>
      Continue your last chat (<code>-c</code>), resume any conversation by ID, run server-side full-text search with live preview, pin/unpin, rename, export to Markdown, delete, or run zero-trace ephemeral chats (<code>--temp</code>).
    </td>
    <td width="50%" valign="top">
      <h3>📎 Files, Images, Gems &amp; Memories</h3>
      Attach code, PDFs, logs, or screenshots via <code>-f</code> or inline <code>@path</code>, download generated images (<code>--save-images</code>), chat with custom/system <strong>Gems</strong>, and manage <strong>Saved Memories</strong> without leaving your shell.
    </td>
  </tr>
</table>

---

## 📸 Gallery

### Full-Screen TUI (`gemini` Aurora theme)
Collapsible sidebar with Pinned & Recent chats, expanded thinking trace, syntax-highlighted numbered code fences, grounded web sources, and `@file` attachment chips:

<p align="center">
  <img src="assets/tui-chat.png" alt="bard-cli full-screen TUI conversation with sidebar, thinking trace, syntax-highlighted code block, web sources, and file attachment chip" width="900" />
</p>

### Power-User Overlays
Switch models & thinking depth (`Ctrl+T`) or jump to any action/conversation with fuzzy matching (`Ctrl+P`):

<table>
  <tr>
    <td width="50%" align="center">
      <img src="assets/tui-model-picker.png" alt="Model and thinking depth picker overlay" />
      <sub><strong>Model &amp; Thinking Depth Picker</strong> (<code>Ctrl+T</code>) — toggle <code>low / medium / high</code> with <code>←/→</code> and save defaults with <code>Ctrl+S</code></sub>
    </td>
    <td width="50%" align="center">
      <img src="assets/tui-palette.png" alt="Fuzzy command palette overlay" />
      <sub><strong>Fuzzy Command Palette</strong> (<code>Ctrl+P</code>) — instant access to every action and recent conversation</sub>
    </td>
  </tr>
</table>

### Server-Side Full-Text Search (`Ctrl+F`)
Search your entire Gemini Web history and inspect conversation turns side-by-side (`Tab` preview) before opening:

<p align="center">
  <img src="assets/tui-search.png" alt="Server-side full-text search overlay with split live preview pane" width="900" />
</p>

### One-Shot Prompts, Unix Piping & Structured JSON
Built for shell pipelines, commit message generation, log triage, and `jq` scripting:

<p align="center">
  <img src="assets/cli-oneshot.png" alt="bard-cli one-shot CLI usage showing auth status, git diff piping, file attachments with thinking traces, and JSON output" width="900" />
</p>

---

## 🚀 Installation

### From Source (Cargo)

```bash
git clone https://github.com/Basher4/bard-cli.git
cd bard-cli
cargo install --path crates/bard-cli
```

Or build the optimized release binary directly (~6 MB, LTO + stripped):

```bash
cargo build --release
# Binary: target/release/bard-cli
```

> [!TIP]
> Want an even slimmer binary without the full-screen `ratatui` TUI (one-shot + scrolling REPL only)?
> ```bash
> cargo build --release --no-default-features
> ```

---

## ⚡ Quick Start

### 1. Authenticate (10 seconds)

Make sure you are signed into [`gemini.google.com`](https://gemini.google.com) in your browser, then run:

```bash
bard-cli auth login     # Auto-detects Firefox, Chrome, Brave, Chromium, or Orca Browser
bard-cli auth status    # Verify email, cookie source, and Google storage quota
```

<details>
<summary><strong>Manual cookie / headless / environment variable auth options</strong></summary>

```bash
# Pick a specific browser
bard-cli auth login --browser firefox

# Pass cookies manually
bard-cli auth login --psid "<__Secure-1PSID>" --psidts "<__Secure-1PSIDTS>"
bard-cli auth login --cookie "Cookie header string..."

# Or use environment variables (great for CI / containers)
export BARD_1PSID="..."
export BARD_1PSIDTS="..."
# or: export BARD_COOKIE="..."
```

Credentials are stored locally at `~/.config/bard-cli/credentials.json` with `0600` permissions and rotated automatically.

</details>

### 2. Launch the Full-Screen TUI (or Scrolling REPL)

```bash
bard-cli                           # Launches the full-screen TUI on capable TTYs
bard-cli tui -c                    # Resume your most recent chat in the TUI
bard-cli chat c_0123456789abcdef   # Jump straight into a specific conversation
bard-cli --repl                    # Lightweight scrolling REPL with readline history
```

### 3. One-Shot Prompts & Unix Pipelines

```bash
# Ask anything directly from your shell
bard-cli "explain epoll vs io_uring in 5 bullets"

# Pipe stdin as context
git diff --staged | bard-cli "write a concise conventional commit message"

# Attach images, logs, PDFs, or source files (repeatable -f)
bard-cli -m carbon -t high -f crash.png -f app.log "what is causing this panic?"

# Continue your previous conversation
bard-cli -c "now show a minimal Rust fix"

# Ephemeral mode (auto-deleted from Gemini Web history) + JSON for scripting
bard-cli --temp --json "list 3 Rust async runtimes" | jq -r '.text'

# Copy the answer straight to your clipboard
bard-cli --copy "regex to match semantic versions"
```

### 4. Conversations, Models, Gems & Memories

```bash
# Synced Gemini Web conversation management
bard-cli list -n 20
bard-cli search "tokio"
bard-cli show c_0123456789abcdef --show-thoughts
bard-cli export c_0123456789abcdef -o chat.md
bard-cli rename c_0123456789abcdef "Tokio Deadlock Notes"
bard-cli pin c_0123456789abcdef
bard-cli delete c_0123456789abcdef

# Discover live account models, Gems, and Saved Memories
bard-cli models
bard-cli gems
bard-cli --gem "Coding Partner" "review this trait design"
bard-cli memories list
bard-cli memories add "Prefer concise, idiomatic Rust examples"
```

---

## 🎨 Customization & Themes

Configure defaults persistently in `~/.config/bard-cli/config.toml` or via `bard-cli config set`:

```bash
# Model & reasoning defaults
bard-cli config set model neon
bard-cli config set thinking high
bard-cli config set show_thoughts true

# Frontend & appearance
bard-cli config set frontend auto      # auto | tui | repl
bard-cli config set theme gemini       # ansi (default) | gemini (truecolor Aurora) | mono (NO_COLOR)
bard-cli config set icons unicode      # unicode | ascii | nerd
bard-cli config set sidebar auto       # auto | always | never
bard-cli config set mouse true         # true | false (or toggle live with /mouse)
```

| Theme | Description |
|---|---|
| `ansi` _(default)_ | Harmonious multi-hue palette using your terminal's native 16 colors — adapts effortlessly to Catppuccin, Tokyo Night, Gruvbox, or light themes. |
| `gemini` | Curated truecolor **Gemini Aurora** palette (sapphire, violet, emerald, and warm amber) shown in the screenshots above. |
| `mono` | High-contrast monochrome styling (automatically activated whenever `NO_COLOR` is set). |

---

## ⌨️ Keybindings

Everything in `bard-cli` is reachable without touching the mouse (and mouse click/scroll is supported too).

| Context | Shortcut | Action |
|---|---|---|
| **Global** | `Ctrl+P` | Open fuzzy **Command Palette** (actions + jump to conversation) |
| **Global** | `Ctrl+T` | **Model & Thinking Depth** picker (`←/→` depth, `Ctrl+S` save default) |
| **Global** | `Ctrl+F` | **Server-side full-text search** (`Tab` toggles split preview pane) |
| **Global** | `Ctrl+B` | Toggle & focus **Conversations sidebar / drawer** |
| **Global** | `Ctrl+N` / `Ctrl+G` / `Ctrl+Y` | New chat / Edit prompt in `$EDITOR` / Copy last code block |
| **Global** | `Esc` | Close overlay → unqueue follow-up → stop stream → toggle focus |
| **Global** | `Ctrl+C` / `Ctrl+D` / `Ctrl+Z` | Stop / clear / quit · Quit (empty composer) · Suspend to shell |
| **Composer** | `Enter` / `Shift+Enter` (`Ctrl+J`) | Send (or queue follow-up while streaming) / Insert newline |
| **Composer** | `/` / `@` | Slash command popup / Inline file-path attachment chips |
| **Transcript** | `j/k`, `{/}`, `[/]`, `Enter`, `t`, `y/Y`, `/` | Scroll, jump blocks/turns, fold/unfold, toggle thoughts, copy, local find |
| **Sidebar** | `j/k`, `Enter`, `/`, `n`, `p`, `r`, `d` | Navigate, open, filter, new chat, pin, inline rename, delete |

<details>
<summary><strong>Slash commands inside the TUI &amp; REPL</strong></summary>

`/new` · `/model [name]` · `/thinking [low|med|high|off]` · `/gem [name|off]` · `/attach [path]` · `/thoughts` · `/temp` · `/search [query]` · `/memories` · `/copy [code|N]` · `/rename <title>` · `/pin` · `/delete` · `/export <file.md>` · `/theme [ansi|gemini|mono]` · `/mouse [on|off]` · `/refresh` · `/account` · `/help` · `/exit`

</details>

---

## 🏗️ Architecture

`bard-cli` is split into four focused workspace crates with clean separation between protocol, presentation, and UI frontends:

```text
crates/
├── bard-core/   # Auth, browser cookie import & keyring decryption, streaming StreamGenerate & batchexecute client
├── bard-ui/     # Line-oriented presentation layer: Presenter trait, Terminal/Plain/JSON renderers, Markdown, REPL
├── bard-tui/    # Full-screen ratatui TUI (optional Cargo feature `tui`, enabled by default)
└── bard-cli/    # Thin clap CLI binary wiring bard-core to TUI, REPL, or one-shot Presenters
```

Curious about the underlying Gemini Web RPC & streaming protocol? See [GEMINI-WEB-ARCHITECTURE.md](GEMINI-WEB-ARCHITECTURE.md).

---

## 🔒 Privacy & Security

- Talks **directly** to `gemini.google.com` from your machine — no third-party servers or proxies.
- Stored session cookies live exclusively in `~/.config/bard-cli/credentials.json` with strict `0600` file permissions.
- Use `--temp` (or `/temp` in the TUI) whenever you want a chat automatically deleted from your Gemini Web history upon completion.

## 📄 License

Licensed under the [MIT License](Cargo.toml).
