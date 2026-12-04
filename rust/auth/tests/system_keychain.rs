use oxap_auth::{Interaction, Keychain, SystemKeychain};

#[cfg(not(target_os = "macos"))]
#[test]
fn every_operation_is_unavailable_off_macos() {
    use oxap_auth::KeychainError;
    let keychain = SystemKeychain;
    assert_eq!(
        keychain.read("oxap-test", "auth.shared.json"),
        Err(KeychainError::Unavailable)
    );
    assert_eq!(
        keychain.write("oxap-test", "auth.shared.json", "{}", Interaction::Allowed),
        Err(KeychainError::Unavailable)
    );
    assert_eq!(
        keychain.delete("oxap-test", "auth.shared.json", Interaction::Allowed),
        Err(KeychainError::Unavailable)
    );
}

#[cfg(target_os = "macos")]
mod macos {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use oxap_auth::{AuthStore, ProviderAuth, KEYCHAIN_ACCOUNT, LEGACY_KEYCHAIN_ACCOUNT};

    use super::*;

    struct Throwaway(String);

    impl Throwaway {
        fn new(name: &str) -> Option<Self> {
            if std::env::var("OXAP_RUST_KEYCHAIN_INTEGRATION").as_deref() != Ok("1") {
                return None;
            }
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            Some(Self(format!(
                "oxap-test-{name}-{}-{nanos}",
                std::process::id()
            )))
        }
    }

    impl Drop for Throwaway {
        fn drop(&mut self) {
            for account in [KEYCHAIN_ACCOUNT, LEGACY_KEYCHAIN_ACCOUNT] {
                let _ = SystemKeychain.delete(&self.0, account, Interaction::Refused);
            }
        }
    }

    #[test]
    fn an_item_is_written_overwritten_read_and_deleted() {
        let Some(service) = Throwaway::new("roundtrip") else {
            return;
        };
        let keychain = SystemKeychain;
        let service = service.0.as_str();
        assert_eq!(keychain.read(service, KEYCHAIN_ACCOUNT), Ok(None));
        keychain
            .write(service, KEYCHAIN_ACCOUNT, "first", Interaction::Refused)
            .unwrap();
        assert_eq!(
            keychain.read(service, KEYCHAIN_ACCOUNT),
            Ok(Some("first".into()))
        );
        keychain
            .write(service, KEYCHAIN_ACCOUNT, "second", Interaction::Refused)
            .unwrap();
        assert_eq!(
            keychain.read(service, KEYCHAIN_ACCOUNT),
            Ok(Some("second".into()))
        );
        keychain
            .delete(service, KEYCHAIN_ACCOUNT, Interaction::Refused)
            .unwrap();
        assert_eq!(keychain.read(service, KEYCHAIN_ACCOUNT), Ok(None));
        assert_eq!(
            keychain.delete(service, KEYCHAIN_ACCOUNT, Interaction::Refused),
            Ok(())
        );
    }

    #[test]
    fn load_default_moves_a_legacy_item_to_the_shared_account() {
        let Some(service) = Throwaway::new("legacy") else {
            return;
        };
        let keychain = SystemKeychain;
        let service = service.0.as_str();
        let content = r#"{"openai":{"api_key":"synthetic"}}"#;
        keychain
            .write(
                service,
                LEGACY_KEYCHAIN_ACCOUNT,
                content,
                Interaction::Refused,
            )
            .unwrap();
        let home = tempfile::tempdir().unwrap();
        let store = AuthStore::load_default(home.path(), &keychain, service).unwrap();
        assert_eq!(
            store.providers.get("openai"),
            Some(&ProviderAuth::ApiKey {
                key: "synthetic".into(),
                region: None
            })
        );
        assert_eq!(
            keychain.read(service, KEYCHAIN_ACCOUNT),
            Ok(Some(content.into()))
        );
        assert_eq!(keychain.read(service, LEGACY_KEYCHAIN_ACCOUNT), Ok(None));
        assert!(fs::read_dir(home.path()).unwrap().next().is_none());
    }
}
