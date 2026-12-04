use std::collections::HashMap;
use std::path::Path;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::keychain::{Keychain, SaveError};
use crate::oauth::{now_ms, LoginError};
use crate::store::{AuthStore, ProviderAuth, StoreError};
use crate::SystemKeychain;

pub const DEFAULT_REFRESH_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, thiserror::Error)]
pub enum RefreshError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("no OAuth login is stored for {0:?}")]
    NoStoredLogin(String),
    #[error("the inference endpoint does not match the stored login origin")]
    OriginMismatch,
    #[error("the imported login must be renewed by the Codex CLI")]
    CodexCliLoginNeedsRenewal,
    #[error(transparent)]
    Login(#[from] LoginError),
    #[error("the renewed login was not saved: {0}")]
    NotSaved(#[source] SaveError),
    #[error("a concurrent refresh of this login failed")]
    Failed,
    #[error("a concurrent refresh of this login did not finish in time")]
    TimedOut,
}

pub struct RefreshLock {
    state: Mutex<State>,
    settled: Condvar,
    timeout: Duration,
}

#[derive(Default)]
struct State {
    next_generation: u64,
    entries: HashMap<String, Entry>,
}

struct Entry {
    generation: u64,
    started: Instant,
    renewed: Option<bool>,
    waiters: usize,
}

#[derive(Debug, PartialEq, Eq)]
enum Turn {
    Owner(u64),
    Renewed,
    Failed,
    TimedOut,
}

struct Owner<'a> {
    lock: &'a RefreshLock,
    id: &'a str,
    generation: u64,
    renewed: bool,
}

impl Drop for Owner<'_> {
    fn drop(&mut self) {
        self.lock.complete(self.id, self.generation, self.renewed);
    }
}

impl Default for RefreshLock {
    fn default() -> Self {
        Self::with_timeout(DEFAULT_REFRESH_TIMEOUT)
    }
}

impl RefreshLock {
    pub fn with_timeout(timeout: Duration) -> Self {
        Self {
            state: Mutex::default(),
            settled: Condvar::new(),
            timeout,
        }
    }

    pub fn refresh_stored(
        &self,
        home: &Path,
        keychain: &dyn Keychain,
        service: &str,
        id: &str,
        refresh: impl FnOnce(&str, Option<&str>) -> Result<ProviderAuth, LoginError>,
    ) -> Result<ProviderAuth, RefreshError> {
        self.refresh_if(
            id,
            || stored(home, keychain, service, id),
            |auth| AuthStore::save_provider(home, keychain, service, id, auth),
            |_| true,
            refresh,
        )
    }

    pub fn access_for_inference(
        &self,
        home: &Path,
        service: &str,
        id: &str,
        rejected: Option<&str>,
        allows: impl Fn(Option<&str>) -> bool,
        refresh: impl FnOnce(&str, Option<&str>) -> Result<ProviderAuth, LoginError>,
    ) -> Result<String, RefreshError> {
        match self.oauth_for_inference(home, service, id, rejected, allows, refresh)? {
            ProviderAuth::OAuth { access, .. } => Ok(access),
            ProviderAuth::ApiKey { .. } => Err(RefreshError::NoStoredLogin(id.to_owned())),
        }
    }

    pub fn oauth_for_inference(
        &self,
        home: &Path,
        service: &str,
        id: &str,
        rejected: Option<&str>,
        allows: impl Fn(Option<&str>) -> bool,
        refresh: impl FnOnce(&str, Option<&str>) -> Result<ProviderAuth, LoginError>,
    ) -> Result<ProviderAuth, RefreshError> {
        let due = |auth: &ProviderAuth| {
            matches!(
                auth,
                ProviderAuth::OAuth { access, expires, .. }
                    if *expires <= now_ms() || rejected == Some(access.as_str())
            )
        };
        let check = |auth: ProviderAuth| match &auth {
            ProviderAuth::OAuth { provider_data, .. } if allows(provider_data.as_deref()) => {
                Ok(auth)
            }
            ProviderAuth::OAuth { .. } => Err(RefreshError::OriginMismatch),
            ProviderAuth::ApiKey { .. } => Err(RefreshError::NoStoredLogin(id.to_owned())),
        };
        let mut store = AuthStore::load_default(home, &SystemKeychain, service)?;
        let imported = id == "openai-codex" && !store.providers.contains_key(id);
        if imported {
            crate::codex::import_cli(&mut store, home, &SystemKeychain);
        }
        let auth = check(
            store
                .providers
                .remove(id)
                .ok_or_else(|| RefreshError::NoStoredLogin(id.to_owned()))?,
        )?;
        if !due(&auth) {
            return Ok(auth);
        }
        if imported {
            return Err(RefreshError::CodexCliLoginNeedsRenewal);
        }
        self.refresh_if(
            id,
            || stored(home, &SystemKeychain, service, id).and_then(&check),
            |auth| AuthStore::save_system_provider(home, service, id, auth),
            due,
            |token, data| {
                if token.is_empty() {
                    return Err(LoginError::Malformed);
                }
                refresh(token, data)
            },
        )
        .and_then(check)
    }

    fn refresh_if(
        &self,
        id: &str,
        read: impl FnOnce() -> Result<ProviderAuth, RefreshError>,
        write: impl Fn(ProviderAuth) -> Result<(), SaveError>,
        due: impl FnOnce(&ProviderAuth) -> bool,
        refresh: impl FnOnce(&str, Option<&str>) -> Result<ProviderAuth, LoginError>,
    ) -> Result<ProviderAuth, RefreshError> {
        let generation = match self.acquire(id) {
            Turn::Owner(generation) => generation,
            Turn::Renewed => return read(),
            Turn::Failed => return Err(RefreshError::Failed),
            Turn::TimedOut => return Err(RefreshError::TimedOut),
        };
        let mut owner = Owner {
            lock: self,
            id,
            generation,
            renewed: false,
        };
        let current = read()?;
        if !due(&current) {
            owner.renewed = true;
            return Ok(current);
        }
        let renewed = match current {
            ProviderAuth::OAuth {
                refresh: token,
                provider_data,
                ..
            } => refresh(&token, provider_data.as_deref())?,
            ProviderAuth::ApiKey { .. } => return Err(RefreshError::NoStoredLogin(id.to_owned())),
        };
        let save = || write(renewed.clone());
        save().or_else(|_| save()).map_err(RefreshError::NotSaved)?;
        owner.renewed = true;
        Ok(renewed)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn acquire(&self, id: &str) -> Turn {
        let mut state = self.state();
        let Some(entry) = state.entries.get_mut(id) else {
            state.next_generation += 1;
            let generation = state.next_generation;
            state.entries.insert(
                id.to_owned(),
                Entry {
                    generation,
                    started: Instant::now(),
                    renewed: None,
                    waiters: 0,
                },
            );
            return Turn::Owner(generation);
        };
        let generation = entry.generation;
        entry.waiters += 1;
        loop {
            let Some(entry) = state
                .entries
                .get_mut(id)
                .filter(|entry| entry.generation == generation)
            else {
                return Turn::TimedOut;
            };
            if let Some(renewed) = entry.renewed {
                entry.waiters -= 1;
                if entry.waiters == 0 {
                    state.entries.remove(id);
                }
                return if renewed { Turn::Renewed } else { Turn::Failed };
            }
            let remaining = self.timeout.saturating_sub(entry.started.elapsed());
            if remaining.is_zero() {
                state.entries.remove(id);
                self.settled.notify_all();
                return Turn::TimedOut;
            }
            state = self
                .settled
                .wait_timeout(state, remaining)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    fn complete(&self, id: &str, generation: u64, renewed: bool) {
        let mut state = self.state();
        let Some(entry) = state
            .entries
            .get_mut(id)
            .filter(|entry| entry.generation == generation)
        else {
            return;
        };
        if entry.waiters == 0 {
            state.entries.remove(id);
        } else {
            entry.renewed = Some(renewed);
        }
        self.settled.notify_all();
    }
}

fn stored(
    home: &Path,
    keychain: &dyn Keychain,
    service: &str,
    id: &str,
) -> Result<ProviderAuth, RefreshError> {
    AuthStore::load_default(home, keychain, service)?
        .providers
        .remove(id)
        .ok_or_else(|| RefreshError::NoStoredLogin(id.to_owned()))
}

#[cfg(test)]
mod tests {
    use std::thread;

    use super::*;

    impl RefreshLock {
        fn waiting(&self, id: &str) -> usize {
            self.state()
                .entries
                .get(id)
                .map_or(0, |entry| entry.waiters)
        }
    }

    fn wait_for_waiters(lock: &RefreshLock, count: usize) {
        while lock.waiting("p") < count {
            thread::yield_now();
        }
    }

    fn settle_with(renewed: bool) -> Vec<Turn> {
        let lock = RefreshLock::default();
        let Turn::Owner(generation) = lock.acquire("p") else {
            panic!("the first caller owns the refresh");
        };
        thread::scope(|scope| {
            let waiters: Vec<_> = (0..3).map(|_| scope.spawn(|| lock.acquire("p"))).collect();
            wait_for_waiters(&lock, 3);
            lock.complete("p", generation, renewed);
            let turns = waiters.into_iter().map(|w| w.join().unwrap()).collect();
            assert!(matches!(lock.acquire("p"), Turn::Owner(next) if next > generation));
            turns
        })
    }

    #[test]
    fn waiters_share_the_owners_renewal() {
        assert_eq!(
            settle_with(true),
            [Turn::Renewed, Turn::Renewed, Turn::Renewed]
        );
    }

    #[test]
    fn waiters_share_the_owners_failure() {
        assert_eq!(
            settle_with(false),
            [Turn::Failed, Turn::Failed, Turn::Failed]
        );
    }

    #[test]
    fn a_stalled_owner_times_its_waiters_out_and_its_late_result_is_dropped() {
        let lock = RefreshLock::with_timeout(Duration::ZERO);
        let Turn::Owner(stalled) = lock.acquire("p") else {
            panic!("the first caller owns the refresh");
        };
        assert_eq!(lock.acquire("p"), Turn::TimedOut);
        let Turn::Owner(next) = lock.acquire("p") else {
            panic!("a timed-out refresh frees the lock");
        };
        lock.complete("p", stalled, true);
        assert_eq!(lock.waiting("p"), 0);
        assert!(lock.state().entries["p"].renewed.is_none());
        lock.complete("p", next, true);
        assert!(lock.state().entries.is_empty());
    }

    #[test]
    fn other_providers_refresh_independently() {
        let lock = RefreshLock::default();
        assert!(matches!(lock.acquire("a"), Turn::Owner(_)));
        assert!(matches!(lock.acquire("b"), Turn::Owner(_)));
    }

    #[test]
    fn a_panicking_refresh_fails_its_waiters() {
        let lock = RefreshLock::default();
        let home = Path::new("/nonexistent-oxap-refresh-home");
        thread::scope(|scope| {
            let owner = scope.spawn(|| {
                lock.refresh_stored(home, &Stored, "s", "p", |_, _| {
                    wait_for_waiters(&lock, 1);
                    panic!("refresh panicked")
                })
            });
            wait_for_owner(&lock);
            let waiter = scope.spawn(|| lock.acquire("p"));
            assert!(owner.join().is_err());
            assert_eq!(waiter.join().unwrap(), Turn::Failed);
        });
    }

    #[test]
    fn a_waiter_returns_the_login_the_owner_stored() {
        let lock = RefreshLock::default();
        let home = Path::new("/nonexistent-oxap-refresh-home");
        let Turn::Owner(generation) = lock.acquire("p") else {
            panic!("the first caller owns the refresh");
        };
        let renewed = thread::scope(|scope| {
            let waiter =
                scope.spawn(|| lock.refresh_stored(home, &Stored, "s", "p", |_, _| unreachable!()));
            wait_for_waiters(&lock, 1);
            lock.complete("p", generation, true);
            waiter.join().unwrap().unwrap()
        });
        assert!(matches!(renewed, ProviderAuth::OAuth { access, .. } if access == "a"));
    }

    fn wait_for_owner(lock: &RefreshLock) {
        while !lock.state().entries.contains_key("p") {
            thread::yield_now();
        }
    }

    struct Stored;

    impl Keychain for Stored {
        fn read(&self, _: &str, account: &str) -> Result<Option<String>, crate::KeychainError> {
            Ok((account == crate::KEYCHAIN_ACCOUNT)
                .then(|| r#"{"p":{"refresh":"r","access":"a","expires":0}}"#.to_owned()))
        }

        fn write(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: crate::Interaction,
        ) -> Result<(), crate::KeychainError> {
            unreachable!()
        }

        fn delete(
            &self,
            _: &str,
            _: &str,
            _: crate::Interaction,
        ) -> Result<(), crate::KeychainError> {
            unreachable!()
        }
    }
}
