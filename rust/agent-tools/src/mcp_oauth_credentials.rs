use std::path::Path;
use std::sync::Mutex;

use oxap_auth::{AuthStore, Keychain, ProviderAuth};
use serde::{Deserialize, Serialize};

use crate::mcp_oauth::{is_loopback, safe_url};
use crate::mcp_oauth_login::{self, now, post, token_values, Error};

static RENEWAL: Mutex<()> = Mutex::new(());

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
        let _guard = RENEWAL.lock().unwrap_or_else(|err| err.into_inner());
        self.save(
            &format!("mcp:{endpoint}"),
            ProviderAuth::OAuth {
                access: credentials.access,
                refresh: credentials.refresh,
                expires: credentials.expires,
                provider_data: Some(provider_data),
            },
        )
    }

    pub fn access(&self, endpoint: &str, rejected: Option<&str>) -> Result<Option<String>, Error> {
        let _guard = RENEWAL.lock().unwrap_or_else(|err| err.into_inner());
        let id = format!("mcp:{endpoint}");
        let Some(held) = AuthStore::load_default(self.home, self.keychain, self.service)?
            .providers
            .remove(&id)
        else {
            return Ok(None);
        };
        let ProviderAuth::OAuth {
            access,
            refresh,
            expires,
            provider_data: Some(data),
        } = held
        else {
            return Err(Error::Response);
        };
        let registration: Registration =
            serde_json::from_str(&data).map_err(|_| Error::Response)?;
        if registration.resource != endpoint {
            return Err(crate::mcp_oauth::Error::Resource.into());
        }
        let loopback = is_loopback(&safe_url(endpoint, true)?);
        if expires > now()? && rejected != Some(access.as_str()) {
            return mcp_oauth_login::bearer(&access).map(|()| Some(access));
        }
        if refresh.is_empty() {
            return Err(Error::LoginRequired);
        }
        safe_url(&registration.issuer, loopback)?;
        safe_url(&registration.token_endpoint, loopback)?;
        let token = post(&registration.token_endpoint, |request| {
            request.form(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", &refresh),
                ("client_id", &registration.client_id),
                ("resource", endpoint),
            ])
        })?;
        let (access, rotated, expires) = token_values(&token)?;
        if rotated == Some("") {
            return Err(Error::Response);
        }
        let renewed = ProviderAuth::OAuth {
            access: access.to_owned(),
            refresh: rotated.unwrap_or(&refresh).to_owned(),
            expires,
            provider_data: Some(data),
        };
        self.save(&id, renewed.clone())
            .or_else(|_| self.save(&id, renewed))?;
        Ok(Some(access.to_owned()))
    }

    fn save(&self, id: &str, auth: ProviderAuth) -> Result<(), Error> {
        let Self {
            home,
            keychain,
            service,
        } = self;
        Ok(AuthStore::save_provider(
            home, *keychain, service, id, auth,
        )?)
    }
}
