use crate::keychain::{Interaction, Keychain, KeychainError};

#[derive(Debug, Clone, Copy, Default)]
pub struct SystemKeychain;

#[cfg(not(target_os = "macos"))]
impl Keychain for SystemKeychain {
    fn read(&self, _: &str, _: &str) -> Result<Option<String>, KeychainError> {
        Err(KeychainError::Unavailable)
    }

    fn write(&self, _: &str, _: &str, _: &str, _: Interaction) -> Result<(), KeychainError> {
        Err(KeychainError::Unavailable)
    }

    fn delete(&self, _: &str, _: &str, _: Interaction) -> Result<(), KeychainError> {
        Err(KeychainError::Unavailable)
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::sync::{Mutex, MutexGuard, TryLockError};
    use std::thread::sleep;
    use std::time::Duration;

    use security_framework::base::Error;
    use security_framework::os::macos::keychain::SecKeychain;
    use security_framework::os::macos::keychain_item::SecKeychainItem;
    use security_framework::os::macos::passwords::find_generic_password;

    use super::{Interaction, Keychain, KeychainError, SystemKeychain};

    const ITEM_NOT_FOUND: i32 = -25300;
    const DUPLICATE_ITEM: i32 = -25299;
    const INTERACTION_NOT_ALLOWED: i32 = -25308;
    const INTERACTION_REQUIRED: i32 = -25315;
    const BUSY_ATTEMPTS: u32 = 30;
    const BUSY_BACKOFF: Duration = Duration::from_millis(2);

    static LOCK: Mutex<()> = Mutex::new(());

    struct Scope {
        refused: Option<(
            bool,
            security_framework::os::macos::keychain::KeychainUserInteractionLock,
        )>,
        _guard: MutexGuard<'static, ()>,
    }

    impl Scope {
        fn begin(interaction: Interaction) -> Result<Self, KeychainError> {
            let guard = match interaction {
                Interaction::Allowed => LOCK.lock().unwrap_or_else(|err| err.into_inner()),
                Interaction::Refused => try_lock()?,
            };
            let refused = match interaction {
                Interaction::Allowed => None,
                Interaction::Refused => {
                    let previous = SecKeychain::user_interaction_allowed().unwrap_or(true);
                    SecKeychain::disable_user_interaction()
                        .ok()
                        .map(|lock| (previous, lock))
                }
            };
            Ok(Self {
                refused,
                _guard: guard,
            })
        }
    }

    impl Drop for Scope {
        fn drop(&mut self) {
            match self.refused.take() {
                Some((false, lock)) => std::mem::forget(lock),
                restored => drop(restored),
            }
        }
    }

    fn try_lock() -> Result<MutexGuard<'static, ()>, KeychainError> {
        for attempt in 1..=BUSY_ATTEMPTS {
            match LOCK.try_lock() {
                Ok(guard) => return Ok(guard),
                Err(TryLockError::Poisoned(err)) => return Ok(err.into_inner()),
                Err(TryLockError::WouldBlock) if attempt < BUSY_ATTEMPTS => sleep(BUSY_BACKOFF),
                Err(TryLockError::WouldBlock) => break,
            }
        }
        Err(KeychainError::Busy)
    }

    fn classify(err: Error) -> KeychainError {
        match err.code() {
            INTERACTION_NOT_ALLOWED | INTERACTION_REQUIRED => KeychainError::NeedsInteraction,
            _ => KeychainError::Unavailable,
        }
    }

    fn find(
        service: &str,
        account: &str,
    ) -> Result<Option<(Vec<u8>, SecKeychainItem)>, KeychainError> {
        match find_generic_password(None, service, account) {
            Ok((password, item)) => Ok(Some((password.to_vec(), item))),
            Err(err) if err.code() == ITEM_NOT_FOUND => Ok(None),
            Err(err) => Err(classify(err)),
        }
    }

    fn store(service: &str, account: &str, data: &str) -> Result<(), KeychainError> {
        if let Some((_, mut item)) = find(service, account)? {
            return item.set_password(data.as_bytes()).map_err(classify);
        }
        let keychain = SecKeychain::default().map_err(classify)?;
        match keychain.add_generic_password(service, account, data.as_bytes()) {
            Err(err) if err.code() == DUPLICATE_ITEM => match find(service, account)? {
                Some((_, mut item)) => item.set_password(data.as_bytes()).map_err(classify),
                None => Err(KeychainError::Unavailable),
            },
            result => result.map_err(classify),
        }
    }

    impl Keychain for SystemKeychain {
        fn read(&self, service: &str, account: &str) -> Result<Option<String>, KeychainError> {
            let _scope = Scope::begin(Interaction::Refused)?;
            match find(service, account)? {
                Some((data, _)) => String::from_utf8(data)
                    .map(Some)
                    .map_err(|_| KeychainError::Unavailable),
                None => Ok(None),
            }
        }

        fn write(
            &self,
            service: &str,
            account: &str,
            data: &str,
            interaction: Interaction,
        ) -> Result<(), KeychainError> {
            let _scope = Scope::begin(interaction)?;
            store(service, account, data)
        }

        fn delete(
            &self,
            service: &str,
            account: &str,
            interaction: Interaction,
        ) -> Result<(), KeychainError> {
            let _scope = Scope::begin(interaction)?;
            let Some((_, item)) = find(service, account)? else {
                return Ok(());
            };
            item.delete();
            match find(service, account)? {
                Some(_) => Err(KeychainError::Unavailable),
                None => Ok(()),
            }
        }
    }
}
