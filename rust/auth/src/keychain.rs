use std::{io, path::Path};

use crate::store::{
    AuthStore, ProviderAuth, StoreError, KEYCHAIN_ACCOUNT, LEGACY_KEYCHAIN_ACCOUNT,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum KeychainError {
    #[error("the keychain is unavailable")]
    Unavailable,
    #[error("the keychain needs user interaction")]
    NeedsInteraction,
    #[error("the keychain is busy")]
    Busy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interaction {
    Refused,
    Allowed,
}

pub trait Keychain {
    fn read(&self, service: &str, account: &str) -> Result<Option<String>, KeychainError>;
    fn write(
        &self,
        service: &str,
        account: &str,
        data: &str,
        interaction: Interaction,
    ) -> Result<(), KeychainError>;
    fn delete(
        &self,
        service: &str,
        account: &str,
        interaction: Interaction,
    ) -> Result<(), KeychainError>;
}

impl AuthStore {
    pub fn load_default(
        home: &Path,
        keychain: &dyn Keychain,
        service: &str,
    ) -> Result<Self, StoreError> {
        match Self::load_keychain(keychain, service) {
            Ok(Some(store)) => Ok(store),
            Ok(None) | Err(_) => Self::load_file(home),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Keychain(#[from] KeychainError),
    #[error("writing the credential store failed: {0}")]
    File(#[from] io::Error),
}

impl AuthStore {
    pub fn save_system_provider(
        home: &Path,
        service: &str,
        id: &str,
        auth: ProviderAuth,
    ) -> Result<(), SaveError> {
        static SAVE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = SAVE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if cfg!(target_os = "macos") {
            return Self::save_provider(home, &crate::SystemKeychain, service, id, auth);
        }
        let mut store = Self::load_file(home)?;
        store.providers.insert(id.to_owned(), auth);
        Ok(store.save_file(home)?)
    }

    pub fn load_keychain(
        keychain: &dyn Keychain,
        service: &str,
    ) -> Result<Option<Self>, SaveError> {
        Ok(read_keychain(keychain, service)?
            .as_deref()
            .map(Self::parse)
            .transpose()?)
    }

    pub fn save_provider(
        home: &Path,
        keychain: &dyn Keychain,
        service: &str,
        id: &str,
        auth: ProviderAuth,
    ) -> Result<(), SaveError> {
        let mut store = match Self::load_keychain(keychain, service)? {
            Some(store) => store,
            None => Self::load_file(home)?,
        };
        store.providers.insert(id.to_owned(), auth);
        keychain.write(
            service,
            KEYCHAIN_ACCOUNT,
            &store.to_json(),
            Interaction::Allowed,
        )?;
        Ok(())
    }
}

fn read_keychain(keychain: &dyn Keychain, service: &str) -> Result<Option<String>, KeychainError> {
    if let Some(content) = keychain.read(service, KEYCHAIN_ACCOUNT)? {
        return Ok(Some(content));
    }
    let Some(legacy) = keychain.read(service, LEGACY_KEYCHAIN_ACCOUNT)? else {
        return Ok(None);
    };
    if keychain
        .write(service, KEYCHAIN_ACCOUNT, &legacy, Interaction::Refused)
        .is_ok()
    {
        let _ = keychain.delete(service, LEGACY_KEYCHAIN_ACCOUNT, Interaction::Refused);
    }
    Ok(Some(legacy))
}
