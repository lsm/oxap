use std::fmt::Write as _;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::jwt_claims;
use crate::keychain::Keychain;
use crate::oauth::{now_ms, seconds, text, EXPIRY_MARGIN_MS};
use crate::store::{AuthStore, ProviderAuth};

const PROVIDER: &str = "openai-codex";
const CODEX_KEYCHAIN_SERVICE: &str = "Codex Auth";
const MAX_AUTH_BYTES: u64 = 1024 * 1024;

pub fn import_cli(store: &mut AuthStore, home: &Path, keychain: &dyn Keychain) {
    import_from(store, &codex_home(home), keychain);
}

pub fn client_version(home: &Path) -> Option<String> {
    let home = codex_home(home);
    version_field(
        &home.join("models_cache.json"),
        "client_version",
        2 * 1024 * 1024,
    )
    .or_else(|| version_field(&home.join("version.json"), "latest_version", 16 * 1024))
}

fn codex_home(home: &Path) -> PathBuf {
    std::env::var_os("CODEX_HOME")
        .filter(|path| !path.is_empty())
        .map_or_else(|| home.join(".codex"), PathBuf::from)
}

fn version_field(path: &Path, field: &str, limit: u64) -> Option<String> {
    let mut content = Vec::new();
    File::open(path)
        .ok()?
        .take(limit + 1)
        .read_to_end(&mut content)
        .ok()?;
    if content.len() as u64 > limit {
        return None;
    }
    let value: Value = serde_json::from_slice(&content).ok()?;
    let version = value.get(field)?.as_str()?;
    (!version.is_empty() && version.bytes().all(|byte| byte.is_ascii_graphic()))
        .then(|| version.to_owned())
}

fn import_from(store: &mut AuthStore, codex_home: &Path, keychain: &dyn Keychain) {
    if store.providers.contains_key(PROVIDER) {
        return;
    }
    let account = keychain_account(codex_home);
    let auth = keychain
        .read(CODEX_KEYCHAIN_SERVICE, &account)
        .ok()
        .flatten()
        .and_then(|content| parse(content.as_bytes()))
        .or_else(|| read_file(codex_home));
    if let Some(auth) = auth {
        store.providers.insert(PROVIDER.into(), auth);
    }
}

fn keychain_account(codex_home: &Path) -> String {
    let canonical = codex_home.canonicalize();
    let path = canonical.as_deref().unwrap_or(codex_home);
    let digest = Sha256::digest(path.to_string_lossy().as_bytes());
    let mut account = String::from("cli|");
    for byte in &digest[..8] {
        let _ = write!(account, "{byte:02x}");
    }
    account
}

fn read_file(codex_home: &Path) -> Option<ProviderAuth> {
    let mut content = Vec::new();
    File::open(codex_home.join("auth.json"))
        .ok()?
        .take(MAX_AUTH_BYTES + 1)
        .read_to_end(&mut content)
        .ok()?;
    parse(&content)
}

fn parse(content: &[u8]) -> Option<ProviderAuth> {
    if content.len() as u64 > MAX_AUTH_BYTES {
        return None;
    }
    let value: Value = serde_json::from_slice(content).ok()?;
    let tokens = value.get("tokens")?.as_object()?;
    let access = text(tokens, "access_token").filter(|token| !token.is_empty())?;
    let refresh = text(tokens, "refresh_token").filter(|token| !token.is_empty())?;
    let expires = jwt_claims(access)
        .and_then(|claims| seconds(claims.as_object()?, "exp"))
        .and_then(|seconds| seconds.checked_mul(1000)?.checked_sub(EXPIRY_MARGIN_MS))
        .unwrap_or_else(|| now_ms() + 3_600_000);
    let mut data = json!({"source": "codex-cli"});
    if let Some(account) = text(tokens, "account_id").filter(|id| !id.is_empty()) {
        data["account_id"] = json!(account);
    }
    Some(ProviderAuth::OAuth {
        refresh: refresh.into(),
        access: access.into(),
        expires,
        provider_data: Some(data.to_string()),
    })
}

#[cfg(test)]
mod tests {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine;

    use super::*;
    use crate::keychain::{Interaction, KeychainError};

    struct CodexKeychain {
        account: String,
        content: String,
    }

    impl Keychain for CodexKeychain {
        fn read(&self, service: &str, account: &str) -> Result<Option<String>, KeychainError> {
            assert_eq!(service, CODEX_KEYCHAIN_SERVICE);
            assert_eq!(account, self.account);
            Ok(Some(self.content.clone()))
        }

        fn write(&self, _: &str, _: &str, _: &str, _: Interaction) -> Result<(), KeychainError> {
            panic!("import must not write to the keychain")
        }

        fn delete(&self, _: &str, _: &str, _: Interaction) -> Result<(), KeychainError> {
            panic!("import must not delete from the keychain")
        }
    }

    #[test]
    fn imports_a_keychain_login_with_its_account_and_expiry() {
        let claims = URL_SAFE_NO_PAD.encode(br#"{"exp":2000000000}"#);
        let access = format!("header.{claims}.signature");
        let keychain = CodexKeychain {
            account: "cli|0924552c3d13d6fc".into(),
            content: json!({"tokens": {
                "access_token": access, "refresh_token": "fixture-refresh", "account_id": "fixture-account"
            }})
            .to_string(),
        };
        let mut store = AuthStore::default();
        import_from(&mut store, Path::new("/fixture/codex"), &keychain);
        assert_eq!(
            store.providers.get(PROVIDER),
            Some(&ProviderAuth::OAuth {
                refresh: "fixture-refresh".into(),
                access,
                expires: 1_999_999_700_000,
                provider_data: Some(
                    json!({"source": "codex-cli", "account_id": "fixture-account"}).to_string()
                ),
            })
        );
    }

    #[cfg(unix)]
    #[test]
    fn imports_the_keychain_login_through_a_symlinked_codex_home() {
        let directory = tempfile::tempdir().unwrap();
        let home = directory.path().canonicalize().unwrap();
        let link = home.join("linked-home");
        std::os::unix::fs::symlink(&home, &link).unwrap();
        let keychain = CodexKeychain {
            account: keychain_account(&home),
            content:
                r#"{"tokens":{"access_token":"fixture-access","refresh_token":"fixture-refresh"}}"#
                    .into(),
        };
        let mut store = AuthStore::default();
        import_from(&mut store, &link, &keychain);
        assert!(store.providers.contains_key(PROVIDER));
    }

    #[test]
    fn an_oxap_login_takes_precedence_before_the_codex_store_is_opened() {
        let mut store = AuthStore::parse(
            r#"{"openai-codex":{"refresh":"fixture-refresh","access":"fixture-access","expires":0}}"#,
        )
        .unwrap();
        let before = store.clone();
        import_from(
            &mut store,
            Path::new("unused"),
            &CodexKeychain {
                account: "unused".into(),
                content: String::new(),
            },
        );
        assert_eq!(store, before);
    }
}
