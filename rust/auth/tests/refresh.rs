use std::collections::BTreeMap;
use std::sync::Mutex;

use oxap_auth::{
    AuthStore, Interaction, Keychain, KeychainError, LoginError, ProviderAuth, RefreshError,
    RefreshLock, KEYCHAIN_ACCOUNT,
};

const SERVICE: &str = "throwaway-service";

#[derive(Default)]
struct FakeKeychain {
    items: Mutex<BTreeMap<String, String>>,
    failing_writes: Mutex<usize>,
    writes: Mutex<usize>,
}

impl FakeKeychain {
    fn holding(store: &AuthStore) -> Self {
        let keychain = Self::default();
        keychain
            .items
            .lock()
            .unwrap()
            .insert(KEYCHAIN_ACCOUNT.into(), store.to_json());
        keychain
    }

    fn stored(&self) -> AuthStore {
        AuthStore::parse(&self.items.lock().unwrap()[KEYCHAIN_ACCOUNT]).unwrap()
    }
}

impl Keychain for FakeKeychain {
    fn read(&self, service: &str, account: &str) -> Result<Option<String>, KeychainError> {
        assert_eq!(service, SERVICE);
        Ok(self.items.lock().unwrap().get(account).cloned())
    }

    fn write(
        &self,
        service: &str,
        account: &str,
        data: &str,
        _interaction: Interaction,
    ) -> Result<(), KeychainError> {
        assert_eq!(service, SERVICE);
        *self.writes.lock().unwrap() += 1;
        let mut failing = self.failing_writes.lock().unwrap();
        if *failing > 0 {
            *failing -= 1;
            return Err(KeychainError::Busy);
        }
        self.items
            .lock()
            .unwrap()
            .insert(account.into(), data.into());
        Ok(())
    }

    fn delete(
        &self,
        _service: &str,
        _account: &str,
        _interaction: Interaction,
    ) -> Result<(), KeychainError> {
        unreachable!()
    }
}

fn oauth(access: &str, data: Option<&str>) -> ProviderAuth {
    ProviderAuth::OAuth {
        refresh: format!("{access}-refresh"),
        access: access.into(),
        expires: 1_700_000_000_000,
        provider_data: data.map(str::to_owned),
    }
}

fn api_key() -> ProviderAuth {
    ProviderAuth::ApiKey {
        key: "synthetic-openai".into(),
        region: None,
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

fn expired_codex() -> FakeKeychain {
    FakeKeychain::holding(&store(&[
        ("openai-codex", oauth("old", Some("{\"account\":\"a\"}"))),
        ("openai", api_key()),
    ]))
}

#[test]
fn a_renewed_login_is_written_back_beside_the_other_providers() {
    let home = tempfile::tempdir().unwrap();
    let keychain = expired_codex();
    let mut seen = None;
    let renewed = RefreshLock::default()
        .refresh_stored(
            home.path(),
            &keychain,
            SERVICE,
            "openai-codex",
            |token, data| {
                seen = Some((token.to_owned(), data.map(str::to_owned)));
                Ok(oauth("new", data))
            },
        )
        .unwrap();
    assert_eq!(
        seen,
        Some(("old-refresh".into(), Some("{\"account\":\"a\"}".into())))
    );
    assert_eq!(renewed, oauth("new", Some("{\"account\":\"a\"}")));
    assert_eq!(
        keychain.stored(),
        store(&[("openai-codex", renewed), ("openai", api_key())])
    );
    assert!(!home.path().join(".oxap").exists());
}

#[test]
fn an_api_key_is_not_refreshed() {
    let home = tempfile::tempdir().unwrap();
    let keychain = expired_codex();
    let error = RefreshLock::default()
        .refresh_stored(
            home.path(),
            &keychain,
            SERVICE,
            "openai",
            |_, _| unreachable!(),
        )
        .unwrap_err();
    assert!(
        matches!(&error, RefreshError::NoStoredLogin(id) if id == "openai"),
        "{error:?}"
    );
    assert_eq!(*keychain.writes.lock().unwrap(), 0);
}

#[test]
fn a_refused_refresh_keeps_the_stored_login_and_frees_the_lock() {
    let home = tempfile::tempdir().unwrap();
    let keychain = expired_codex();
    let lock = RefreshLock::default();
    let error = lock
        .refresh_stored(home.path(), &keychain, SERVICE, "openai-codex", |_, _| {
            Err(LoginError::Refused("invalid_grant".into()))
        })
        .unwrap_err();
    assert!(matches!(error, RefreshError::Login(_)), "{error:?}");
    assert_eq!(*keychain.writes.lock().unwrap(), 0);
    let renewed = lock
        .refresh_stored(home.path(), &keychain, SERVICE, "openai-codex", |_, _| {
            Ok(oauth("new", None))
        })
        .unwrap();
    assert_eq!(keychain.stored().providers["openai-codex"], renewed);
}

#[test]
fn a_failed_write_back_is_retried_once() {
    let home = tempfile::tempdir().unwrap();
    let keychain = expired_codex();
    *keychain.failing_writes.lock().unwrap() = 1;
    let renewed = RefreshLock::default()
        .refresh_stored(home.path(), &keychain, SERVICE, "openai-codex", |_, _| {
            Ok(oauth("new", None))
        })
        .unwrap();
    assert_eq!(keychain.stored().providers["openai-codex"], renewed);
    assert_eq!(*keychain.writes.lock().unwrap(), 2);

    let keychain = expired_codex();
    *keychain.failing_writes.lock().unwrap() = 2;
    let error = RefreshLock::default()
        .refresh_stored(home.path(), &keychain, SERVICE, "openai-codex", |_, _| {
            Ok(oauth("new", None))
        })
        .unwrap_err();
    assert!(matches!(error, RefreshError::NotSaved(_)), "{error:?}");
    assert_eq!(*keychain.writes.lock().unwrap(), 2);
    assert_eq!(
        keychain.stored().providers["openai-codex"],
        oauth("old", Some("{\"account\":\"a\"}"))
    );
}

#[cfg(target_os = "linux")]
#[test]
fn concurrent_refusals_reuse_the_replacement_saved_for_the_original_access() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Barrier;

    let home = tempfile::tempdir().unwrap();
    let current = ProviderAuth::OAuth {
        refresh: "fixture-refresh".into(),
        access: "original".into(),
        expires: i64::MAX,
        provider_data: None,
    };
    store(&[("github-copilot", current), ("openai", api_key())])
        .save_file(home.path())
        .unwrap();
    let replacement = ProviderAuth::OAuth {
        refresh: "fixture-refresh".into(),
        access: "replacement".into(),
        expires: i64::MAX,
        provider_data: None,
    };
    let lock = RefreshLock::default();
    let exchange_count = AtomicUsize::new(0);
    let start = Barrier::new(2);
    let run = || {
        start.wait();
        lock.access_for_inference(
            home.path(),
            SERVICE,
            "github-copilot",
            Some("original"),
            |_| true,
            |_, _| {
                exchange_count.fetch_add(1, Ordering::Relaxed);
                Ok(replacement.clone())
            },
        )
        .unwrap()
    };
    std::thread::scope(|scope| {
        let first = scope.spawn(run);
        let second = scope.spawn(run);
        assert_eq!(first.join().unwrap(), "replacement");
        assert_eq!(second.join().unwrap(), "replacement");
    });
    assert_eq!(exchange_count.load(Ordering::Relaxed), 1);
    assert_eq!(
        AuthStore::load_file(home.path()).unwrap(),
        store(&[("github-copilot", replacement), ("openai", api_key())])
    );
}
