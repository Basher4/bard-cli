use anyhow::Result;
use crossterm::cursor::Show;
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
    KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, BeginSynchronizedUpdate, EndSynchronizedUpdate,
    EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;
use std::io::{self, Stdout, Write};
use std::sync::atomic::{AtomicBool, Ordering};

static KEYBOARD_ENHANCED: AtomicBool = AtomicBool::new(false);
static MOUSE_ENABLED: AtomicBool = AtomicBool::new(false);
static ACTIVE: AtomicBool = AtomicBool::new(false);

pub type TuiTerminal = Terminal<CrosstermBackend<Stdout>>;

/// RAII terminal guard that initializes raw mode, alternate screen, bracketed
/// paste, optional mouse capture, and kitty keyboard enhancement, and guarantees
/// complete restoration in reverse order on drop, panic, or Ctrl+Z suspend.
pub struct TerminalGuard {
    terminal: TuiTerminal,
    mouse_enabled: bool,
    keyboard_enhanced: bool,
}

impl TerminalGuard {
    pub fn enter(enable_mouse: bool) -> Result<Self> {
        install_panic_hook();

        let keyboard_enhanced = enter_terminal_modes(enable_mouse)?;
        let backend = CrosstermBackend::new(io::stdout());
        let mut terminal = Terminal::new(backend)?;
        terminal.clear()?;

        Ok(Self {
            terminal,
            mouse_enabled: enable_mouse,
            keyboard_enhanced,
        })
    }

    pub fn terminal_mut(&mut self) -> &mut TuiTerminal {
        &mut self.terminal
    }

    pub fn keyboard_enhanced(&self) -> bool {
        self.keyboard_enhanced
    }

    pub fn mouse_enabled(&self) -> bool {
        self.mouse_enabled
    }

    pub fn set_mouse(&mut self, enabled: bool) -> Result<()> {
        if self.mouse_enabled == enabled {
            return Ok(());
        }
        let mut out = io::stdout();
        if enabled {
            execute!(out, EnableMouseCapture)?;
        } else {
            execute!(out, DisableMouseCapture)?;
        }
        self.mouse_enabled = enabled;
        MOUSE_ENABLED.store(enabled, Ordering::SeqCst);
        Ok(())
    }

    /// Render a frame wrapped in synchronized output escape sequences to avoid tearing.
    pub fn draw_synchronized<F>(&mut self, f: F) -> io::Result<()>
    where
        F: FnOnce(&mut ratatui::Frame),
    {
        let _ = execute!(io::stdout(), BeginSynchronizedUpdate);
        let res = self.terminal.draw(f);
        let _ = execute!(io::stdout(), EndSynchronizedUpdate);
        let _ = io::stdout().flush();
        res.map(|_| ())
    }

    /// Temporarily restore the terminal (e.g., to spawn `$EDITOR` or handle `Ctrl+Z`),
    /// run `action`, then re-enter TUI modes and force a clean full redraw.
    pub fn with_suspended<T, F>(&mut self, action: F) -> Result<T>
    where
        F: FnOnce() -> T,
    {
        restore_terminal_modes();
        let output = action();
        self.keyboard_enhanced = enter_terminal_modes(self.mouse_enabled)?;
        self.terminal.clear()?;
        Ok(output)
    }

    /// Handle Unix `Ctrl+Z` suspend: restore terminal cleanly, send SIGSTOP,
    /// and re-initialize on resume (SIGCONT).
    #[cfg(unix)]
    pub fn suspend_to_shell(&mut self) -> Result<()> {
        self.with_suspended(|| {
            // SAFETY: raising SIGSTOP on the current process is safe and standard on Unix.
            unsafe {
                libc::raise(libc::SIGSTOP);
            }
        })
    }

    #[cfg(not(unix))]
    pub fn suspend_to_shell(&mut self) -> Result<()> {
        Ok(())
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore_terminal_modes();
    }
}

fn enter_terminal_modes(enable_mouse: bool) -> Result<bool> {
    enable_raw_mode()?;
    let mut out = io::stdout();
    execute!(out, EnterAlternateScreen, EnableBracketedPaste)?;

    if enable_mouse {
        execute!(out, EnableMouseCapture)?;
    }

    // Enable Kitty keyboard enhancement directly on known-supporting terminals
    // without calling `supports_keyboard_enhancement()`, which can block for 2s
    // on terminals/multiplexers that don't reply to CSI ? u.
    let kb = terminal_supports_kitty_keys();
    if kb {
        let _ = execute!(
            out,
            PushKeyboardEnhancementFlags(
                KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
                    | KeyboardEnhancementFlags::REPORT_ALTERNATE_KEYS
            )
        );
    }

    KEYBOARD_ENHANCED.store(kb, Ordering::SeqCst);
    MOUSE_ENABLED.store(enable_mouse, Ordering::SeqCst);
    ACTIVE.store(true, Ordering::SeqCst);
    Ok(kb)
}

fn terminal_supports_kitty_keys() -> bool {
    if std::env::var_os("TMUX").is_some() || std::env::var_os("STY").is_some() {
        return false;
    }
    if std::env::var_os("KITTY_WINDOW_ID").is_some()
        || std::env::var_os("GHOSTTY_RESOURCES_DIR").is_some()
        || std::env::var_os("WEZTERM_EXECUTABLE").is_some()
        || std::env::var_os("ALACRITTY_SOCKET").is_some()
    {
        return true;
    }
    if let Ok(tp) = std::env::var("TERM_PROGRAM") {
        let low = tp.to_ascii_lowercase();
        if matches!(
            low.as_str(),
            "kitty" | "ghostty" | "wezterm" | "iterm.app" | "alacritty" | "foot" | "rio"
        ) {
            return true;
        }
    }
    if let Ok(term) = std::env::var("TERM") {
        let low = term.to_ascii_lowercase();
        if low.contains("kitty")
            || low.contains("ghostty")
            || low.contains("wezterm")
            || low.contains("alacritty")
            || low.contains("foot")
        {
            return true;
        }
    }
    false
}

/// Idempotent reverse-order cleanup safe to call from Drop or a panic hook.
pub fn restore_terminal_modes() {
    if !ACTIVE.swap(false, Ordering::SeqCst) {
        return;
    }
    let mut out = io::stdout();
    if KEYBOARD_ENHANCED.swap(false, Ordering::SeqCst) {
        let _ = execute!(out, PopKeyboardEnhancementFlags);
    }
    if MOUSE_ENABLED.swap(false, Ordering::SeqCst) {
        let _ = execute!(out, DisableMouseCapture);
    }
    let _ = execute!(
        out,
        EndSynchronizedUpdate,
        DisableBracketedPaste,
        LeaveAlternateScreen,
        Show
    );
    let _ = disable_raw_mode();
    let _ = out.flush();
}

fn install_panic_hook() {
    static INSTALLED: AtomicBool = AtomicBool::new(false);
    if INSTALLED.swap(true, Ordering::SeqCst) {
        return;
    }
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_terminal_modes();
        prev(info);
    }));
}
