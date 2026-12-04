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

    #[test]
    fn decrypts_chromium_v10_and_v11_cookies() {
        use crate::auth::browser::decrypt_chromium_cookie;
        use aes::Aes128;
        use cbc::cipher::{block_padding::Pkcs7, BlockEncryptMut, KeyIvInit};
        use pbkdf2::pbkdf2_hmac;
        use sha1::Sha1;
        use sha2::{Digest, Sha256};

        type Aes128CbcEnc = cbc::Encryptor<Aes128>;

        let encrypt_blob = |prefix: &[u8; 3], password: &str, plaintext: &[u8]| -> Vec<u8> {
            let mut key = [0u8; 16];
            pbkdf2_hmac::<Sha1>(password.as_bytes(), b"saltysalt", 1, &mut key);
            let iv = [b' '; 16];
            let mut buf = vec![0u8; plaintext.len() + 16];
            buf[..plaintext.len()].copy_from_slice(plaintext);
            let ct = Aes128CbcEnc::new(&key.into(), &iv.into())
                .encrypt_padded_mut::<Pkcs7>(&mut buf, plaintext.len())
                .unwrap();
            let mut out = prefix.to_vec();
            out.extend_from_slice(ct);
            out
        };

        // 1. Legacy v10 ("peanuts") without host hash prefix
        let blob_v10 = encrypt_blob(b"v10", "peanuts", b"g.a000_test_psid_value");
        assert_eq!(
            decrypt_chromium_cookie(&blob_v10, ".google.com", None).as_deref(),
            Some("g.a000_test_psid_value")
        );

        // 2. Modern Chrome/Brave v11 with keyring password + 32-byte SHA256(host_key) prefix
        let host = ".google.com";
        let mut payload = Sha256::digest(host.as_bytes()).to_vec();
        payload.extend_from_slice(b"g.a000_brave_v11_secret");
        let blob_v11 = encrypt_blob(b"v11", "MySuperSecretKeyringPass==", &payload);
        assert_eq!(
            decrypt_chromium_cookie(&blob_v11, host, Some("MySuperSecretKeyringPass==")).as_deref(),
            Some("g.a000_brave_v11_secret")
        );
        // Wrong/missing password must not succeed
        assert!(decrypt_chromium_cookie(&blob_v11, host, None).is_none());
    }
}
