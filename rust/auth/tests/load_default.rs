use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use oxap_auth::{
    AuthStore, Interaction, Keychain, KeychainError, ProviderAuth, KEYCHAIN_ACCOUNT,
    LEGACY_KEYCHAIN_ACCOUNT,
};

const SERVICE: &str = "throwaway-service";

#[derive(Default)]
struct FakeKeychain {
    items: RefCell<BTreeMap<(String, String), String>>,
    failure: Option<KeychainError>,
    refuse_writes: bool,
    interactions: RefCell<Vec<Interaction>>,
}

impl FakeKeychain {
    fn with(items: &[(&str, &str)]) -> Self {
        let keychain = Self::default();
        for (account, data) in items {
            keychain
                .items
                .borrow_mut()
                .insert((SERVICE.into(), (*account).into()), (*data).into());
        }
        keychain
    }

    fn accounts(&self) -> Vec<String> {
        self.items
            .borrow()
            .keys()
            .map(|(_, account)| account.clone())
            .collect()
    }
}

impl Keychain for FakeKeychain {
    fn read(&self, service: &str, account: &str) -> Result<Option<String>, KeychainError> {
        if let Some(failure) = self.failure {
            return Err(failure);
        }
        Ok(self
            .items
            .borrow()
            .get(&(service.into(), account.into()))
            .cloned())
    }

    fn write(
        &self,
        service: &str,
        account: &str,
        data: &str,
        interaction: Interaction,
    ) -> Result<(), KeychainError> {
        self.interactions.borrow_mut().push(interaction);
        if self.refuse_writes {
            return Err(KeychainError::Unavailable);
        }
        self.items
            .borrow_mut()
            .insert((service.into(), account.into()), data.into());
        Ok(())
    }

    fn delete(
        &self,
        service: &str,
        account: &str,
        interaction: Interaction,
    ) -> Result<(), KeychainError> {
        self.interactions.borrow_mut().push(interaction);
        self.items
            .borrow_mut()
            .remove(&(service.into(), account.into()));
        Ok(())
    }
}

fn store_with(id: &str, key: &str) -> AuthStore {
    let mut store = AuthStore::default();
    store.providers.insert(
        id.into(),
        ProviderAuth::ApiKey {
            key: key.into(),
            region: None,
        },
    );
    store
}

fn home_with_file(store: &AuthStore) -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    write_file(home.path(), &store.to_json());
    home
}

fn write_file(home: &Path, content: &str) {
    fs::create_dir_all(home.join(".oxap")).unwrap();
    fs::write(home.join(".oxap/auth.json"), content).unwrap();
}

#[test]
fn shared_keychain_account_wins_over_the_file() {
    let home = home_with_file(&store_with("file", "synthetic-file"));
    let shared = store_with("keychain", "synthetic-keychain");
    let keychain = FakeKeychain::with(&[(KEYCHAIN_ACCOUNT, &shared.to_json())]);
    assert_eq!(
        AuthStore::load_default(home.path(), &keychain, SERVICE).unwrap(),
        shared
    );
}

#[test]
fn legacy_keychain_account_is_read_and_moved_to_the_shared_account_without_a_prompt() {
    let home = home_with_file(&store_with("file", "synthetic-file"));
    let legacy = store_with("legacy", "synthetic-legacy");
    let keychain = FakeKeychain::with(&[(LEGACY_KEYCHAIN_ACCOUNT, &legacy.to_json())]);
    assert_eq!(
        AuthStore::load_default(home.path(), &keychain, SERVICE).unwrap(),
        legacy
    );
    assert_eq!(keychain.accounts(), vec![KEYCHAIN_ACCOUNT.to_owned()]);
    assert_eq!(
        keychain.interactions.borrow().as_slice(),
        [Interaction::Refused, Interaction::Refused]
    );
    assert_eq!(
        AuthStore::load_default(home.path(), &keychain, SERVICE).unwrap(),
        legacy
    );
}

#[test]
fn legacy_account_stays_when_the_move_is_refused() {
    let home = tempfile::tempdir().unwrap();
    let legacy = store_with("legacy", "synthetic-legacy");
    let mut keychain = FakeKeychain::with(&[(LEGACY_KEYCHAIN_ACCOUNT, &legacy.to_json())]);
    keychain.refuse_writes = true;
    assert_eq!(
        AuthStore::load_default(home.path(), &keychain, SERVICE).unwrap(),
        legacy
    );
    assert_eq!(
        keychain.accounts(),
        vec![LEGACY_KEYCHAIN_ACCOUNT.to_owned()]
    );
}

#[test]
fn empty_keychain_falls_back_to_the_file() {
    let file = store_with("file", "synthetic-file");
    let home = home_with_file(&file);
    let keychain = FakeKeychain::default();
    assert_eq!(
        AuthStore::load_default(home.path(), &keychain, SERVICE).unwrap(),
        file
    );
    assert!(keychain.accounts().is_empty());
}

#[test]
fn unreachable_keychain_falls_back_to_the_file() {
    let file = store_with("file", "synthetic-file");
    let home = home_with_file(&file);
    for failure in [
        KeychainError::Unavailable,
        KeychainError::NeedsInteraction,
        KeychainError::Busy,
    ] {
        let keychain = FakeKeychain {
            failure: Some(failure),
            ..FakeKeychain::default()
        };
        assert_eq!(
            AuthStore::load_default(home.path(), &keychain, SERVICE).unwrap(),
            file,
            "{failure:?}"
        );
    }
}

#[test]
fn unparseable_keychain_content_falls_back_to_the_file() {
    let file = store_with("file", "synthetic-file");
    let home = home_with_file(&file);
    let keychain = FakeKeychain::with(&[(KEYCHAIN_ACCOUNT, "not json")]);
    assert_eq!(
        AuthStore::load_default(home.path(), &keychain, SERVICE).unwrap(),
        file
    );
}

#[test]
fn keychain_is_read_under_the_given_service_only() {
    let home = tempfile::tempdir().unwrap();
    let keychain = FakeKeychain::with(&[(
        KEYCHAIN_ACCOUNT,
        &store_with("other", "synthetic-other").to_json(),
    )]);
    assert_eq!(
        AuthStore::load_default(home.path(), &keychain, "another-service").unwrap(),
        AuthStore::default()
    );
}

#[test]
fn empty_keychain_and_no_file_is_an_empty_store_and_a_broken_file_is_an_error() {
    let home = tempfile::tempdir().unwrap();
    assert_eq!(
        AuthStore::load_default(home.path(), &FakeKeychain::default(), SERVICE).unwrap(),
        AuthStore::default()
    );
    write_file(home.path(), "[]");
    assert!(AuthStore::load_default(home.path(), &FakeKeychain::default(), SERVICE).is_err());
}
