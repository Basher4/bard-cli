use ratatui::style::{Color, Modifier, Style};

/// Semantic color roles for the TUI.
///
/// - `ansi` (default): tasteful multi-hue palette using the terminal's own 16
///   colors (never painting a global background), so it looks lively and
///   harmonious on any terminal theme (Catppuccin, Tokyo Night, Gruvbox, light, etc.).
/// - `gemini`: curated truecolor "Gemini Aurora" palette (cool sapphire/violet
///   for Gemini, emerald for user turns, warm amber for pins/langs/highlights).
/// - `mono`: `NO_COLOR`-compliant monochrome styling.
#[derive(Debug, Clone)]
pub struct Theme {
    pub name: &'static str,

    // Base typography
    pub fg: Style,
    pub fg_bold: Style,
    pub muted: Style,
    pub muted_bold: Style,

    // Primary focus & brand identity
    pub accent: Style,
    pub accent_bold: Style,
    pub brand_spark: Style,
    pub brand_name: Style,

    // Turn roles (clear visual separation between User vs Gemini)
    pub user_bar: Style,
    pub assistant_name: Style,
    pub model_badge: Style,
    pub thinking_badge: Style,
    pub gem_badge: Style,

    // Markdown & code
    pub h1: Style,
    pub h2: Style,
    pub h3: Style,
    pub bullet: Style,
    pub quote_bar: Style,
    pub quote_text: Style,
    pub thought: Style,
    pub thought_gutter: Style,
    pub link: Style,
    pub link_domain: Style,
    pub code_inline: Style,
    pub code_fence: Style,
    pub code_lang: Style,
    pub code_keyword: Style,
    pub code_string: Style,
    pub code_comment: Style,
    pub code_number: Style,

    // Navigation & semantic accents
    pub pin: Style,
    pub section_pinned: Style,
    pub section_recent: Style,
    pub active_dot: Style,
    pub chip_name: Style,
    pub chip_size: Style,
    pub prompt_focused: Style,
    pub status_key: Style,
    pub status_help_key: Style,
    pub fuzzy_match: Style,

    // Status & feedback
    pub warn: Style,
    pub warn_bold: Style,
    pub danger: Style,
    pub danger_bold: Style,
    pub ok: Style,

    // Selections & search
    pub selected_row: Style,
    pub unfocused_selected_row: Style,
    pub find_match: Style,
    pub find_current: Style,
    pub surface_bg: Option<Color>,
}

impl Theme {
    pub fn from_name(name: &str) -> Self {
        if std::env::var_os("NO_COLOR").is_some() {
            return Self::mono();
        }
        match name.trim().to_ascii_lowercase().as_str() {
            "gemini" | "truecolor" => Self::gemini(),
            "mono" | "none" | "plain" => Self::mono(),
            _ => Self::ansi(),
        }
    }

    pub fn ansi() -> Self {
        Self {
            name: "ansi",

            fg: Style::default(),
            fg_bold: Style::default().add_modifier(Modifier::BOLD),
            muted: Style::default().add_modifier(Modifier::DIM),
            muted_bold: Style::default().add_modifier(Modifier::DIM | Modifier::BOLD),

            accent: Style::default().fg(Color::Cyan),
            accent_bold: Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
            brand_spark: Style::default()
                .fg(Color::LightMagenta)
                .add_modifier(Modifier::BOLD),
            brand_name: Style::default()
                .fg(Color::LightBlue)
                .add_modifier(Modifier::BOLD),

            user_bar: Style::default().fg(Color::Green),
            assistant_name: Style::default()
                .fg(Color::LightBlue)
                .add_modifier(Modifier::BOLD),
            model_badge: Style::default()
                .fg(Color::LightCyan)
                .add_modifier(Modifier::BOLD),
            thinking_badge: Style::default().fg(Color::LightMagenta),
            gem_badge: Style::default().fg(Color::Green),

            h1: Style::default()
                .fg(Color::LightBlue)
                .add_modifier(Modifier::BOLD),
            h2: Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
            h3: Style::default()
                .fg(Color::Magenta)
                .add_modifier(Modifier::BOLD),
            bullet: Style::default().fg(Color::Cyan),
            quote_bar: Style::default().fg(Color::Blue),
            quote_text: Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::DIM | Modifier::ITALIC),
            thought: Style::default()
                .fg(Color::Magenta)
                .add_modifier(Modifier::ITALIC),
            thought_gutter: Style::default()
                .fg(Color::Magenta)
                .add_modifier(Modifier::DIM),
            link: Style::default()
                .fg(Color::LightBlue)
                .add_modifier(Modifier::UNDERLINED),
            link_domain: Style::default()
                .fg(Color::Green)
                .add_modifier(Modifier::DIM),
            code_inline: Style::default().fg(Color::Yellow),
            code_fence: Style::default()
                .fg(Color::Blue)
                .add_modifier(Modifier::DIM),
            code_lang: Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
            code_keyword: Style::default().fg(Color::Magenta),
            code_string: Style::default().fg(Color::Green),
            code_comment: Style::default().add_modifier(Modifier::DIM | Modifier::ITALIC),
            code_number: Style::default().fg(Color::Yellow),

            pin: Style::default().fg(Color::Yellow),
            section_pinned: Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
            section_recent: Style::default()
                .fg(Color::Blue)
                .add_modifier(Modifier::BOLD),
            active_dot: Style::default().fg(Color::Green),
            chip_name: Style::default().fg(Color::Cyan),
            chip_size: Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::DIM),
            prompt_focused: Style::default()
                .fg(Color::Green)
                .add_modifier(Modifier::BOLD),
            status_key: Style::default().fg(Color::Cyan),
            status_help_key: Style::default().fg(Color::LightMagenta),
            fuzzy_match: Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),

            warn: Style::default().fg(Color::Yellow),
            warn_bold: Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
            danger: Style::default().fg(Color::Red),
            danger_bold: Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
            ok: Style::default().fg(Color::Green),

            selected_row: Style::default()
                .fg(Color::LightCyan)
                .add_modifier(Modifier::BOLD),
            unfocused_selected_row: Style::default().fg(Color::Cyan),
            find_match: Style::default().fg(Color::Black).bg(Color::Yellow),
            find_current: Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
            surface_bg: None,
        }
    }

    /// Curated truecolor Gemini Aurora theme.
    pub fn gemini() -> Self {
        let sky = Color::Rgb(103, 212, 255);
        let blue = Color::Rgb(116, 168, 255);
        let violet = Color::Rgb(189, 147, 249);
        let emerald = Color::Rgb(80, 216, 144);
        let amber = Color::Rgb(246, 200, 102);
        let coral = Color::Rgb(244, 118, 128);
        let muted = Color::Rgb(138, 149, 168);
        let fence = Color::Rgb(88, 104, 132);
        let surface = Color::Rgb(28, 34, 48);

        Self {
            name: "gemini",

            fg: Style::default().fg(Color::Rgb(230, 236, 245)),
            fg_bold: Style::default()
                .fg(Color::Rgb(244, 248, 255))
                .add_modifier(Modifier::BOLD),
            muted: Style::default().fg(muted),
            muted_bold: Style::default().fg(muted).add_modifier(Modifier::BOLD),

            accent: Style::default().fg(sky),
            accent_bold: Style::default().fg(sky).add_modifier(Modifier::BOLD),
            brand_spark: Style::default().fg(violet).add_modifier(Modifier::BOLD),
            brand_name: Style::default().fg(blue).add_modifier(Modifier::BOLD),

            user_bar: Style::default().fg(emerald),
            assistant_name: Style::default().fg(blue).add_modifier(Modifier::BOLD),
            model_badge: Style::default().fg(sky).add_modifier(Modifier::BOLD),
            thinking_badge: Style::default().fg(violet),
            gem_badge: Style::default().fg(emerald),

            h1: Style::default().fg(blue).add_modifier(Modifier::BOLD),
            h2: Style::default().fg(sky).add_modifier(Modifier::BOLD),
            h3: Style::default().fg(violet).add_modifier(Modifier::BOLD),
            bullet: Style::default().fg(sky),
            quote_bar: Style::default().fg(blue),
            quote_text: Style::default()
                .fg(Color::Rgb(166, 184, 210))
                .add_modifier(Modifier::ITALIC),
            thought: Style::default().fg(violet).add_modifier(Modifier::ITALIC),
            thought_gutter: Style::default().fg(Color::Rgb(132, 98, 186)),
            link: Style::default().fg(blue).add_modifier(Modifier::UNDERLINED),
            link_domain: Style::default().fg(emerald),
            code_inline: Style::default().fg(amber).bg(surface),
            code_fence: Style::default().fg(fence),
            code_lang: Style::default().fg(amber).add_modifier(Modifier::BOLD),
            code_keyword: Style::default().fg(violet),
            code_string: Style::default().fg(emerald),
            code_comment: Style::default().fg(muted).add_modifier(Modifier::ITALIC),
            code_number: Style::default().fg(amber),

            pin: Style::default().fg(amber),
            section_pinned: Style::default().fg(amber).add_modifier(Modifier::BOLD),
            section_recent: Style::default().fg(blue).add_modifier(Modifier::BOLD),
            active_dot: Style::default().fg(emerald),
            chip_name: Style::default().fg(sky),
            chip_size: Style::default().fg(amber),
            prompt_focused: Style::default().fg(emerald).add_modifier(Modifier::BOLD),
            status_key: Style::default().fg(sky),
            status_help_key: Style::default().fg(violet),
            fuzzy_match: Style::default().fg(amber).add_modifier(Modifier::BOLD),

            warn: Style::default().fg(amber),
            warn_bold: Style::default().fg(amber).add_modifier(Modifier::BOLD),
            danger: Style::default().fg(coral),
            danger_bold: Style::default().fg(coral).add_modifier(Modifier::BOLD),
            ok: Style::default().fg(emerald),

            selected_row: Style::default()
                .fg(sky)
                .bg(surface)
                .add_modifier(Modifier::BOLD),
            unfocused_selected_row: Style::default()
                .fg(Color::Rgb(220, 228, 242))
                .bg(surface),
            find_match: Style::default().fg(Color::Rgb(20, 24, 30)).bg(amber),
            find_current: Style::default()
                .fg(Color::Rgb(20, 24, 30))
                .bg(sky)
                .add_modifier(Modifier::BOLD),
            surface_bg: Some(surface),
        }
    }

    /// Monochrome theme (`NO_COLOR` compliant).
    pub fn mono() -> Self {
        let bold = Style::default().add_modifier(Modifier::BOLD);
        let dim = Style::default().add_modifier(Modifier::DIM);
        let dim_italic = Style::default().add_modifier(Modifier::DIM | Modifier::ITALIC);
        Self {
            name: "mono",
            fg: Style::default(),
            fg_bold: bold,
            muted: dim,
            muted_bold: Style::default().add_modifier(Modifier::DIM | Modifier::BOLD),
            accent: bold,
            accent_bold: bold,
            brand_spark: bold,
            brand_name: bold,
            user_bar: bold,
            assistant_name: bold,
            model_badge: bold,
            thinking_badge: dim_italic,
            gem_badge: bold,
            h1: bold,
            h2: bold,
            h3: bold,
            bullet: bold,
            quote_bar: dim,
            quote_text: dim_italic,
            thought: dim_italic,
            thought_gutter: dim,
            link: Style::default().add_modifier(Modifier::UNDERLINED),
            link_domain: dim,
            code_inline: bold,
            code_fence: dim,
            code_lang: bold,
            code_keyword: bold,
            code_string: Style::default(),
            code_comment: dim_italic,
            code_number: Style::default(),
            pin: bold,
            section_pinned: bold,
            section_recent: dim,
            active_dot: bold,
            chip_name: bold,
            chip_size: dim,
            prompt_focused: bold,
            status_key: bold,
            status_help_key: bold,
            fuzzy_match: Style::default().add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
            warn: bold,
            warn_bold: Style::default().add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
            danger: Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED),
            danger_bold: Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED),
            ok: bold,
            selected_row: Style::default().add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
            unfocused_selected_row: Style::default(),
            find_match: Style::default().add_modifier(Modifier::REVERSED),
            find_current: Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED),
            surface_bg: None,
        }
    }
}

/// Icon set with safe Unicode / pure ASCII / Nerd Font profiles.
#[derive(Debug, Clone, Copy)]
pub struct Icons {
    pub spark: &'static str,
    pub user_bar: &'static str,
    pub focus_bar: &'static str,
    pub select_bar: &'static str,
    pub thought_bar: &'static str,
    pub collapsed: &'static str,
    pub expanded: &'static str,
    pub pin: &'static str,
    pub gem: &'static str,
    pub prompt: &'static str,
    pub stream_cursor: &'static str,
    pub stopped: &'static str,
    pub error: &'static str,
    pub ok: &'static str,
    pub close: &'static str,
    pub ellipsis: &'static str,
    pub dot: &'static str,
    pub down_arrow: &'static str,
    pub return_arrow: &'static str,
    pub spinner: &'static [&'static str],
}

const UNICODE_SPINNER: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
const ASCII_SPINNER: &[&str] = &["-", "\\", "|", "/"];

impl Icons {
    pub fn from_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "ascii" => Self::ascii(),
            "nerd" => Self::nerd(),
            _ => Self::unicode(),
        }
    }

    pub fn unicode() -> Self {
        Self {
            spark: "✦",
            user_bar: "▎",
            focus_bar: "┃",
            select_bar: "▌",
            thought_bar: "┊",
            collapsed: "▸",
            expanded: "▾",
            pin: "★",
            gem: "⌁",
            prompt: "›",
            stream_cursor: "▍",
            stopped: "■",
            error: "✕",
            ok: "✓",
            close: "×",
            ellipsis: "…",
            dot: "·",
            down_arrow: "↓",
            return_arrow: "↩",
            spinner: UNICODE_SPINNER,
        }
    }

    pub fn ascii() -> Self {
        Self {
            spark: "*",
            user_bar: "|",
            focus_bar: "|",
            select_bar: ">",
            thought_bar: ":",
            collapsed: ">",
            expanded: "v",
            pin: "*",
            gem: "@",
            prompt: ">",
            stream_cursor: "_",
            stopped: "x",
            error: "!",
            ok: "+",
            close: "x",
            ellipsis: "...",
            dot: ".",
            down_arrow: "v",
            return_arrow: "<-",
            spinner: ASCII_SPINNER,
        }
    }

    pub fn nerd() -> Self {
        Self {
            spark: "󰚩",
            gem: "",
            pin: "",
            ..Self::unicode()
        }
    }

    pub fn spinner_frame(&self, tick: u64) -> &'static str {
        let len = self.spinner.len().max(1);
        self.spinner[(tick as usize) % len]
    }
}
