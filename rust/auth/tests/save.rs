use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use oxap_auth::{
    AuthStore, Interaction, Keychain, KeychainError, ProviderAuth, SaveError, KEYCHAIN_ACCOUNT,
    LEGACY_KEYCHAIN_ACCOUNT,
};

const SERVICE: &str = "throwaway-service";

#[derive(Default)]
struct FakeKeychain {
    items: RefCell<BTreeMap<String, String>>,
    failure: Option<KeychainError>,
    interactions: RefCell<Vec<Interaction>>,
}

impl FakeKeychain {
    fn with(account: &str, data: &str) -> Self {
        let keychain = Self::default();
        keychain
            .items
            .borrow_mut()
            .insert(account.into(), data.into());
        keychain
    }

    fn stored(&self) -> AuthStore {
        AuthStore::parse(&self.items.borrow()[KEYCHAIN_ACCOUNT]).unwrap()
    }
}

impl Keychain for FakeKeychain {
    fn read(&self, service: &str, account: &str) -> Result<Option<String>, KeychainError> {
        assert_eq!(service, SERVICE);
        if let Some(failure) = self.failure {
            return Err(failure);
        }
        Ok(self.items.borrow().get(account).cloned())
    }

    fn write(
        &self,
        service: &str,
        account: &str,
        data: &str,
        interaction: Interaction,
    ) -> Result<(), KeychainError> {
        assert_eq!(service, SERVICE);
        self.interactions.borrow_mut().push(interaction);
        if let Some(failure) = self.failure {
            return Err(failure);
        }
        self.items
            .borrow_mut()
            .insert(account.into(), data.into());
        Ok(())
    }

    fn delete(
        &self,
        service: &str,
        account: &str,
        interaction: Interaction,
    ) -> Result<(), KeychainError> {
        assert_eq!(service, SERVICE);
        self.interactions.borrow_mut().push(interaction);
        self.items.borrow_mut().remove(account);
        Ok(())
    }
}

fn api_key(key: &str) -> ProviderAuth {
    ProviderAuth::ApiKey {
        key: key.into(),
        region: None,
    }
}

fn oauth(access: &str) -> ProviderAuth {
    ProviderAuth::OAuth {
        refresh: format!("{access}-refresh"),
        access: access.into(),
        expires: 1_700_000_000_000,
        provider_data: None,
    }
}

fn store(entries: &[(&str, ProviderAuth)]) -> AuthStore {
    AuthStore {
        providers: entries
            .iter()
            .map(|(id, auth)| ((*id).to_owned(), auth.clone()))
            .collect(),
    }
}

fn write_file(home: &Path, content: &str) {
    fs::create_dir_all(home.join(".oxap")).unwrap();
    fs::write(home.join(".oxap/auth.json"), content).unwrap();
}

#[test]
fn a_saved_login_joins_the_keychain_entries_and_may_prompt() {
    let home = tempfile::tempdir().unwrap();
    let keychain = FakeKeychain::with(
        KEYCHAIN_ACCOUNT,
        &store(&[("openai", api_key("synthetic-openai"))]).to_json(),
    );
    AuthStore::save_provider(
        home.path(),
        &keychain,
        SERVICE,
        "anthropic",
        oauth("synthetic-access"),
    )
    .unwrap();
    assert_eq!(
        keychain.stored(),
        store(&[
            ("anthropic", oauth("synthetic-access")),
            ("openai", api_key("synthetic-openai")),
        ])
    );
    assert_eq!(
        keychain.interactions.borrow().as_slice(),
        [Interaction::Allowed]
    );
    assert!(!home.path().join(".oxap").exists());
}

#[test]
fn a_saved_login_replaces_that_provider_only() {
    let home = tempfile::tempdir().unwrap();
    let keychain = FakeKeychain::with(
        KEYCHAIN_ACCOUNT,
        &store(&[
            ("anthropic", oauth("synthetic-old")),
            ("openai", api_key("synthetic-openai")),
        ])
        .to_json(),
    );
    AuthStore::save_provider(
        home.path(),
        &keychain,
        SERVICE,
        "anthropic",
        oauth("synthetic-new"),
    )
    .unwrap();
    assert_eq!(
        keychain.stored(),
        store(&[
            ("anthropic", oauth("synthetic-new")),
            ("openai", api_key("synthetic-openai")),
        ])
    );
}

#[test]
fn an_empty_keychain_starts_from_the_file_and_leaves_the_file_alone() {
    let home = tempfile::tempdir().unwrap();
    let file = store(&[("zai", api_key("synthetic-zai"))]).to_json();
    write_file(home.path(), &file);
    let keychain = FakeKeychain::default();
    AuthStore::save_provider(home.path(), &keychain, SERVICE, "openai", api_key("k")).unwrap();
    assert_eq!(
        keychain.stored(),
        store(&[("openai", api_key("k")), ("zai", api_key("synthetic-zai"))])
    );
    assert_eq!(
        fs::read_to_string(home.path().join(".oxap/auth.json")).unwrap(),
        file
    );
}

#[test]
fn a_legacy_keychain_account_is_carried_into_the_saved_store() {
    let home = tempfile::tempdir().unwrap();
    let keychain = FakeKeychain::with(
        LEGACY_KEYCHAIN_ACCOUNT,
        &store(&[("zai", api_key("synthetic-zai"))]).to_json(),
    );
    AuthStore::save_provider(home.path(), &keychain, SERVICE, "openai", api_key("k")).unwrap();
    assert_eq!(
        keychain.stored(),
        store(&[("openai", api_key("k")), ("zai", api_key("synthetic-zai"))])
    );
    assert!(!keychain
        .items
        .borrow()
        .contains_key(LEGACY_KEYCHAIN_ACCOUNT));
}

#[test]
fn an_unreachable_keychain_fails_the_save_and_writes_no_file() {
    for failure in [
        KeychainError::Unavailable,
        KeychainError::NeedsInteraction,
        KeychainError::Busy,
    ] {
        let home = tempfile::tempdir().unwrap();
        let keychain = FakeKeychain {
            failure: Some(failure),
            ..FakeKeychain::default()
        };
        let error =
            AuthStore::save_provider(home.path(), &keychain, SERVICE, "openai", api_key("k"))
                .unwrap_err();
        assert!(
            matches!(error, SaveError::Keychain(found) if found == failure),
            "{error:?}"
        );
        assert!(!home.path().join(".oxap").exists());
    }
}

#[test]
fn an_unreadable_keychain_item_is_not_overwritten() {
    let home = tempfile::tempdir().unwrap();
    let keychain = FakeKeychain::with(KEYCHAIN_ACCOUNT, "not json");
    let error = AuthStore::save_provider(home.path(), &keychain, SERVICE, "openai", api_key("k"))
        .unwrap_err();
    assert!(matches!(error, SaveError::Store(_)), "{error:?}");
    assert_eq!(keychain.items.borrow()[KEYCHAIN_ACCOUNT], "not json");
    assert!(keychain.interactions.borrow().is_empty());
}
