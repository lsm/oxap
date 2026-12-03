use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};
use std::path::Path;
use std::sync::{LazyLock, Mutex};

use oxap_auth::{AuthStore, Keychain, KeychainError, ProviderAuth, SaveError};
use serde::{Deserialize, Serialize};

use crate::mcp_oauth::{is_loopback, safe_url};
use crate::mcp_oauth_login::{self, now, post, token_values, Error};

type FailedRenewals = HashMap<(String, String), u64>;

static RENEWAL: LazyLock<Mutex<FailedRenewals>> = LazyLock::new(Mutex::default);
static FINGERPRINT: LazyLock<RandomState> = LazyLock::new(RandomState::new);

pub struct CredentialStore<'a> {
    pub home: &'a Path,
    pub keychain: &'a dyn Keychain,
    pub service: &'a str,
}

#[derive(Deserialize, Serialize)]
struct Registration {
    issuer: String,
    client_id: String,
    token_endpoint: String,
    resource: String,
    scope: Option<String>,
}

impl CredentialStore<'_> {
    pub fn login(&self, endpoint: &str, show_url: &mut dyn FnMut(&str)) -> Result<(), Error> {
        let credentials = mcp_oauth_login::login(endpoint, show_url)?;
        let registration = Registration {
            issuer: credentials.issuer,
            client_id: credentials.client_id,
            token_endpoint: credentials.token_endpoint,
            resource: credentials.resource,
            scope: credentials.scope,
        };
        let provider_data = serde_json::to_string(&registration).map_err(|_| Error::Response)?;
        let mut failures = RENEWAL.lock().unwrap_or_else(|err| err.into_inner());
        let id = format!("mcp:{endpoint}");
        self.save(
            &id,
            ProviderAuth::OAuth {
                access: credentials.access,
                refresh: credentials.refresh,
                expires: credentials.expires,
                provider_data: Some(provider_data),
            },
        )?;
        failures.remove(&(self.service.to_owned(), id));
        Ok(())
    }

    pub fn access(&self, endpoint: &str, rejected: Option<&str>) -> Result<Option<String>, Error> {
        let mut failures = RENEWAL.lock().unwrap_or_else(|err| err.into_inner());
        let id = format!("mcp:{endpoint}");
        let (mut store, migrate) = match AuthStore::load_keychain(self.keychain, self.service) {
            Ok(Some(store)) => (store, Ok(false)),
            Ok(None) => (AuthStore::load_file(self.home)?, Ok(true)),
            Err(SaveError::Keychain(KeychainError::Unavailable)) if !cfg!(target_os = "macos") => {
                (AuthStore::load_file(self.home)?, Ok(false))
            }
            Err(err) => (AuthStore::load_file(self.home)?, Err(err)),
        };
        let Some(held) = store.providers.remove(&id) else {
            return Ok(None);
        };
        let ProviderAuth::OAuth {
            access,
            refresh,
            expires,
            provider_data: Some(data),
        } = &held
        else {
            return Err(Error::Response);
        };
        let registration: Registration = serde_json::from_str(data).map_err(|_| Error::Response)?;
        if registration.resource != endpoint {
            return Err(crate::mcp_oauth::Error::Resource.into());
        }
        let loopback = is_loopback(&safe_url(endpoint, true)?);
        if *expires > now()? && rejected != Some(access.as_str()) {
            return mcp_oauth_login::bearer(access).map(|()| Some(access.to_owned()));
        }
        let migrate = migrate?;
        if refresh.is_empty() {
            return Err(Error::LoginRequired);
        }
        let key = (self.service.to_owned(), id.clone());
        let fingerprint = FINGERPRINT.hash_one(refresh);
        if failures.get(&key) == Some(&fingerprint) {
            return Err(Error::LoginRequired);
        }
        if migrate {
            self.save(&id, held.clone())
                .map_err(|_| Error::LoginRequired)?;
        }
        let (access, renewed) = match renew(registration, refresh, data.clone(), loopback) {
            Ok(result) => result,
            Err(err) => {
                failures.insert(key, fingerprint);
                return Err(err);
            }
        };
        failures.remove(&key);
        self.save(&id, renewed.clone())
            .or_else(|_| self.save(&id, renewed))?;
        Ok(Some(access))
    }

    fn save(&self, id: &str, auth: ProviderAuth) -> Result<(), Error> {
        let Self {
            home,
            keychain,
            service,
        } = self;
        match AuthStore::save_provider(home, *keychain, service, id, auth.clone()) {
            Err(SaveError::Keychain(KeychainError::Unavailable)) if !cfg!(target_os = "macos") => {
                let mut store = AuthStore::load_file(home)?;
                store.providers.insert(id.to_owned(), auth);
                store.save_file(home).map_err(Error::SaveFile)
            }
            result => Ok(result?),
        }
    }
}

fn renew(
    registration: Registration,
    refresh: &str,
    data: String,
    loopback: bool,
) -> Result<(String, ProviderAuth), Error> {
    safe_url(&registration.issuer, loopback)?;
    safe_url(&registration.token_endpoint, loopback)?;
    let token = post(&registration.token_endpoint, |request| {
        request.form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh),
            ("client_id", registration.client_id.as_str()),
            ("resource", registration.resource.as_str()),
        ])
    })?;
    let (access, rotated, expires) = token_values(&token)?;
    if rotated == Some("") {
        return Err(Error::Response);
    }
    let renewed = ProviderAuth::OAuth {
        access: access.to_owned(),
        refresh: rotated.unwrap_or(refresh).to_owned(),
        expires,
        provider_data: Some(data),
    };
    Ok((access.to_owned(), renewed))
}
