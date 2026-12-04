use crate::error::{BardError, Result};
use crate::types::{ConversationContext, ThinkingLevel};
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
            _ => {
                return Err(BardError::Config(format!(
                    "unknown config key '{key}'. Valid keys: model, thinking, show_thoughts, browser, locale, timeout_secs"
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
