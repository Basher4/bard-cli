pub mod auth;
pub mod client;
pub mod config;
pub mod error;
pub mod protocol;
pub mod types;

pub use auth::{BrowserChoice, Credentials};
pub use client::GeminiClient;
pub use config::{AppConfig, LocalState};
pub use error::{BardError, Result};
pub use types::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::normalize_cid;
    use crate::protocol::parse_wrb_frames;

    #[test]
    fn parses_wrb_frames() {
        let wire = ")]}'\n\n90\n[[\"wrb.fr\",\"MaZiqc\",\"[null,null,[[\\\"c_abc\\\",\\\"Hello\\\"]]]\",null,null,null,\"generic\"]]\n25\n[[\"e\",4,null,null,100]]\n";
        let frames = parse_wrb_frames(wire);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].0.as_deref(), Some("MaZiqc"));
        assert_eq!(frames[0].1[2][0][0].as_str(), Some("c_abc"));
    }

    #[test]
    fn resolves_models_and_thinking_variants() {
        let cat = ModelCatalog {
            models: vec![
                ModelInfo {
                    id: "56fdd199312815e2".into(),
                    name: "4 Hydrogen".into(),
                    label: "4 Hydrogen".into(),
                    description: "Everyday help".into(),
                    is_default: false,
                    thinking_variants: vec![],
                },
                ModelInfo {
                    id: "e6fa609c3fa255c0".into(),
                    name: "Neon".into(),
                    label: "4 Neon".into(),
                    description: "Deeper analysis".into(),
                    is_default: true,
                    thinking_variants: vec![
                        ThinkingVariant {
                            level: ThinkingLevel::Low,
                            model_id: "e6fa609c3fa255c0".into(),
                        },
                        ThinkingVariant {
                            level: ThinkingLevel::High,
                            model_id: "797f3d0293f288ad".into(),
                        },
                    ],
                },
            ],
        };

        let (id, label) = cat.resolve(Some("neon"), Some(ThinkingLevel::High)).unwrap();
        assert_eq!(id, "797f3d0293f288ad");
        assert_eq!(label, "4 Neon (high)");

        let (id, _) = cat.resolve(Some("hydrogen"), None).unwrap();
        assert_eq!(id, "56fdd199312815e2");

        let (id, _) = cat.resolve(None, None).unwrap();
        assert_eq!(id, "e6fa609c3fa255c0");
    }

    #[test]
    fn normalizes_conversation_ids() {
        assert_eq!(normalize_cid("abc123"), "c_abc123");
        assert_eq!(normalize_cid("c_abc123"), "c_abc123");
        assert_eq!(normalize_cid("  c_abc123  "), "c_abc123");
    }
}
