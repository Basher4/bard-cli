use crate::error::{BardError, Result};
use crate::types::{ConversationContext, ConversationSummary, ThinkingLevel};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

pub fn config_dir() -> Result<PathBuf> {
    let base = dirs::config_dir()
        .ok_or_else(|| BardError::Config("could not determine user config directory".into()))?;
    Ok(base.join("bard-cli"))
}

pub fn config_path() -> Result<PathBuf> {
    Ok(config_dir()?.join("config.toml"))
}

pub fn credentials_path() -> Result<PathBuf> {
    Ok(config_dir()?.join("credentials.json"))
}

pub fn state_path() -> Result<PathBuf> {
    Ok(config_dir()?.join("state.json"))
}

pub fn history_path() -> Result<PathBuf> {
    Ok(config_dir()?.join("repl_history.txt"))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    /// Preferred model name or hex ID (e.g. "neon", "carbon", "hydrogen", "auto").
    #[serde(default)]
    pub default_model: Option<String>,
    /// Preferred thinking level ("low", "medium", "high").
    #[serde(default)]
    pub default_thinking: Option<ThinkingLevel>,
    /// Whether to display model reasoning traces by default.
    #[serde(default = "default_show_thoughts")]
    pub show_thoughts: bool,
    /// Preferred browser source for `auth login` ("auto", "firefox", "orca", "chrome", "brave", "chromium").
    #[serde(default = "default_browser")]
    pub browser: String,
    /// Language locale sent to Gemini Web (e.g. "en").
    #[serde(default = "default_locale")]
    pub locale: String,
    /// Request timeout in seconds for streaming responses.
    #[serde(default = "default_timeout_secs")]
    pub timeout_secs: u64,
    /// Interactive UI preferences (TUI / REPL).
    #[serde(default)]
    pub ui: UiConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiConfig {
    /// Interactive frontend: "auto" | "tui" | "repl".
    #[serde(default = "default_frontend")]
    pub frontend: String,
    /// TUI color theme: "ansi" | "gemini" | "mono".
    #[serde(default = "default_theme")]
    pub theme: String,
    /// TUI icon set: "unicode" | "ascii" | "nerd".
    #[serde(default = "default_icons")]
    pub icons: String,
    /// Enable mouse support in TUI.
    #[serde(default = "default_mouse")]
    pub mouse: bool,
    /// Sidebar visibility: "auto" | "always" | "never".
    #[serde(default = "default_sidebar")]
    pub sidebar: String,
    /// Thinking trace display: "collapsed" | "expanded" | "hidden".
    #[serde(default = "default_thoughts_mode")]
    pub thoughts: String,
    /// Max prose wrap width in TUI transcript.
    #[serde(default = "default_max_width")]
    pub max_width: u16,
}

fn default_frontend() -> String {
    "auto".to_string()
}

fn default_theme() -> String {
    "ansi".to_string()
}

fn default_icons() -> String {
    "unicode".to_string()
}

fn default_mouse() -> bool {
    true
}

fn default_sidebar() -> String {
    "auto".to_string()
}

fn default_thoughts_mode() -> String {
    "collapsed".to_string()
}

fn default_max_width() -> u16 {
    100
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            frontend: default_frontend(),
            theme: default_theme(),
            icons: default_icons(),
            mouse: default_mouse(),
            sidebar: default_sidebar(),
            thoughts: default_thoughts_mode(),
            max_width: default_max_width(),
        }
    }
}

fn default_show_thoughts() -> bool {
    false
}

fn default_browser() -> String {
    "auto".to_string()
}

fn default_locale() -> String {
    "en".to_string()
}

fn default_timeout_secs() -> u64 {
    120
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            default_model: None,
            default_thinking: None,
            show_thoughts: default_show_thoughts(),
            browser: default_browser(),
            locale: default_locale(),
            timeout_secs: default_timeout_secs(),
            ui: UiConfig::default(),
        }
    }
}

impl AppConfig {
    pub fn load() -> Result<Self> {
        let path = config_path()?;
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = fs::read_to_string(&path)?;
        toml::from_str(&text).map_err(|e| BardError::Config(format!("invalid {}: {e}", path.display())))
    }

    pub fn save(&self) -> Result<()> {
        let path = config_path()?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let text = toml::to_string_pretty(self)
            .map_err(|e| BardError::Config(format!("failed to serialize config: {e}")))?;
        fs::write(&path, text)?;
        Ok(())
    }

    pub fn set_key(&mut self, key: &str, value: &str) -> Result<()> {
        match key {
            "default_model" | "model" => {
                self.default_model = if value.is_empty() || value == "none" || value == "default" {
                    None
                } else {
                    Some(value.to_string())
                };
            }
            "default_thinking" | "thinking" => {
                if value.is_empty() || value == "none" || value == "default" {
                    self.default_thinking = None;
                } else {
                    self.default_thinking = Some(
                        ThinkingLevel::parse(value)
                            .ok_or_else(|| BardError::Config(format!("invalid thinking level '{value}' (use low|medium|high)")))?,
                    );
                }
            }
            "show_thoughts" | "thoughts" => {
                self.show_thoughts = matches!(value.to_ascii_lowercase().as_str(), "true" | "1" | "yes" | "on");
            }
            "browser" => {
                self.browser = value.to_ascii_lowercase();
            }
            "locale" => {
                self.locale = value.to_string();
            }
            "timeout_secs" | "timeout" => {
                self.timeout_secs = value
                    .parse()
                    .map_err(|_| BardError::Config(format!("invalid timeout_secs '{value}'")))?;
            }
            "frontend" | "ui.frontend" => {
                let v = value.to_ascii_lowercase();
                if !matches!(v.as_str(), "auto" | "tui" | "repl") {
                    return Err(BardError::Config(format!(
                        "invalid frontend '{value}' (use auto|tui|repl)"
                    )));
                }
                self.ui.frontend = v;
            }
            "theme" | "ui.theme" => {
                let v = value.to_ascii_lowercase();
                if !matches!(v.as_str(), "ansi" | "gemini" | "mono") {
                    return Err(BardError::Config(format!(
                        "invalid theme '{value}' (use ansi|gemini|mono)"
                    )));
                }
                self.ui.theme = v;
            }
            "icons" | "ui.icons" => {
                let v = value.to_ascii_lowercase();
                if !matches!(v.as_str(), "unicode" | "ascii" | "nerd") {
                    return Err(BardError::Config(format!(
                        "invalid icons '{value}' (use unicode|ascii|nerd)"
                    )));
                }
                self.ui.icons = v;
            }
            "mouse" | "ui.mouse" => {
                self.ui.mouse = matches!(
                    value.to_ascii_lowercase().as_str(),
                    "true" | "1" | "yes" | "on"
                );
            }
            "sidebar" | "ui.sidebar" => {
                let v = value.to_ascii_lowercase();
                if !matches!(v.as_str(), "auto" | "always" | "never") {
                    return Err(BardError::Config(format!(
                        "invalid sidebar '{value}' (use auto|always|never)"
                    )));
                }
                self.ui.sidebar = v;
            }
            "ui.thoughts" => {
                let v = value.to_ascii_lowercase();
                if !matches!(v.as_str(), "collapsed" | "expanded" | "hidden") {
                    return Err(BardError::Config(format!(
                        "invalid ui.thoughts '{value}' (use collapsed|expanded|hidden)"
                    )));
                }
                self.ui.thoughts = v;
            }
            "max_width" | "ui.max_width" => {
                self.ui.max_width = value
                    .parse::<u16>()
                    .map_err(|_| BardError::Config(format!("invalid max_width '{value}'")))?
                    .clamp(40, 240);
            }
            _ => {
                return Err(BardError::Config(format!(
                    "unknown config key '{key}'. Valid keys: model, thinking, show_thoughts, browser, locale, timeout_secs, frontend, theme, icons, mouse, sidebar, ui.thoughts, max_width"
                )));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LocalState {
    pub last_context: Option<ConversationContext>,
    pub last_title: Option<String>,
    #[serde(default)]
    pub cached_conversations: Vec<ConversationSummary>,
}

impl LocalState {
    pub fn load() -> Self {
        let Ok(path) = state_path() else {
            return Self::default();
        };
        fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<()> {
        let path = state_path()?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, serde_json::to_string_pretty(self)?)?;
        Ok(())
    }
}
