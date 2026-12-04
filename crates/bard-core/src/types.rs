use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Thinking intensity supported by Gemini reasoning models.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThinkingLevel {
    Low,
    Medium,
    High,
}

impl ThinkingLevel {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "low" | "fast" | "l" => Some(Self::Low),
            "medium" | "med" | "balanced" | "m" => Some(Self::Medium),
            "high" | "deep" | "thorough" | "h" => Some(Self::High),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }
}

impl std::fmt::Display for ThinkingLevel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelInfo {
    /// Hex model identifier sent in `x-goog-ext-525001261-jspb`.
    pub id: String,
    /// Short name (e.g. "Auto", "4 Hydrogen", "Neon", "Carbon").
    pub name: String,
    /// Display label (e.g. "4 Neon", "4 Carbon").
    pub label: String,
    /// Human-readable description (e.g. "Deeper analysis").
    pub description: String,
    /// Whether this model is the account default.
    pub is_default: bool,
    /// Variant hex IDs for thinking levels if available (e.g. medium/high).
    pub thinking_variants: Vec<ThinkingVariant>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThinkingVariant {
    pub level: ThinkingLevel,
    pub model_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ModelCatalog {
    pub models: Vec<ModelInfo>,
}

impl ModelCatalog {
    pub fn default_model(&self) -> Option<&ModelInfo> {
        self.models
            .iter()
            .find(|m| m.is_default)
            .or_else(|| self.models.first())
    }

    /// Resolve a user query ("neon", "4 carbon", "hydrogen", "auto", or raw 16-hex ID)
    /// plus an optional thinking level into `(model_hex_id, display_name)`.
    pub fn resolve(&self, query: Option<&str>, thinking: Option<ThinkingLevel>) -> Option<(String, String)> {
        let model = match query {
            None => self.default_model()?,
            Some(raw) => {
                let q = raw.trim().to_ascii_lowercase();
                if q.len() == 16 && q.chars().all(|c| c.is_ascii_hexdigit()) {
                    return Some((q.clone(), q));
                }
                self.models
                    .iter()
                    .find(|m| {
                        m.id.eq_ignore_ascii_case(&q)
                            || m.name.to_ascii_lowercase() == q
                            || m.label.to_ascii_lowercase() == q
                    })
                    .or_else(|| {
                        self.models.iter().find(|m| {
                            m.name.to_ascii_lowercase().contains(&q)
                                || m.label.to_ascii_lowercase().contains(&q)
                                || m.description.to_ascii_lowercase().contains(&q)
                        })
                    })?
            }
        };

        if let Some(level) = thinking {
            if let Some(variant) = model.thinking_variants.iter().find(|v| v.level == level) {
                return Some((
                    variant.model_id.clone(),
                    format!("{} ({})", model.label, level),
                ));
            }
        }
        Some((model.id.clone(), model.label.clone()))
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ConversationContext {
    pub cid: String,
    pub rid: String,
    pub rcid: String,
}

impl ConversationContext {
    pub fn is_empty(&self) -> bool {
        self.cid.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UploadedFile {
    pub remote_path: String,
    pub file_name: String,
    pub mime_type: String,
}

#[derive(Debug, Clone, Default)]
pub struct SendRequest {
    pub prompt: String,
    pub model_id: Option<String>,
    pub context: ConversationContext,
    pub files: Vec<PathBuf>,
    pub gem_id: Option<String>,
    pub temporary: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebSource {
    pub title: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeneratedImage {
    pub url: String,
    pub title: String,
    pub alt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TurnResult {
    pub context: ConversationContext,
    pub text: String,
    pub thoughts: Option<String>,
    pub sources: Vec<WebSource>,
    pub images: Vec<GeneratedImage>,
    pub title: Option<String>,
    pub model_label: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StreamEvent {
    Metadata {
        cid: String,
        rid: String,
        rcid: String,
    },
    ThoughtDelta {
        delta: String,
    },
    TextDelta {
        delta: String,
    },
    Done(TurnResult),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversationSummary {
    pub id: String,
    pub title: String,
    pub updated_at: Option<i64>,
    pub last_rcid: Option<String>,
    pub pinned: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversationListPage {
    pub items: Vec<ConversationSummary>,
    pub next_page_token: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHit {
    pub conversation_id: String,
    pub title: String,
    pub snippet: Option<String>,
    pub updated_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversationTurn {
    pub rid: String,
    pub rcid: String,
    pub user_prompt: String,
    pub assistant_text: String,
    pub thoughts: Option<String>,
    pub model_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversationDetail {
    pub id: String,
    pub title: Option<String>,
    pub turns: Vec<ConversationTurn>,
}

impl ConversationDetail {
    pub fn last_context(&self) -> ConversationContext {
        if let Some(last) = self.turns.last() {
            ConversationContext {
                cid: self.id.clone(),
                rid: last.rid.clone(),
                rcid: last.rcid.clone(),
            }
        } else {
            ConversationContext {
                cid: self.id.clone(),
                ..Default::default()
            }
        }
    }

    pub fn to_markdown(&self) -> String {
        let mut out = String::new();
        let heading = self.title.as_deref().unwrap_or(&self.id);
        out.push_str(&format!("# {}\n\n", heading));
        out.push_str(&format!("_Conversation ID: `{}`_\n\n---\n\n", self.id));
        for turn in &self.turns {
            out.push_str("## User\n\n");
            out.push_str(&turn.user_prompt);
            out.push_str("\n\n## Gemini\n\n");
            if let Some(thoughts) = &turn.thoughts {
                out.push_str("<details>\n<summary>Thinking</summary>\n\n");
                out.push_str(thoughts);
                out.push_str("\n\n</details>\n\n");
            }
            out.push_str(&turn.assistant_text);
            out.push_str("\n\n---\n\n");
        }
        out
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Gem {
    pub id: String,
    pub name: String,
    pub description: String,
    pub is_custom: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryItem {
    pub id: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageQuota {
    pub used_bytes: u64,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountInfo {
    pub email: Option<String>,
    pub user_id: Option<String>,
    pub build_label: String,
    pub cookie_source: String,
    pub cookie_count: usize,
    pub storage: Option<StorageQuota>,
}
