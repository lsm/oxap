use std::collections::BTreeMap;
use std::io;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use oxap_provider::{
    allows_anonymous, AnthropicOptions, Context, Discoverer, ListedModel, ListingCache, Model,
    RateLimits, Reading, ResponsesOptions, StreamOptions, UsageAnswer, UsageCache, UsageClock,
    UsageStatus, AZURE_OPENAI_RESPONSES_API, OPENAI_CODEX_RESPONSES_API, OPENAI_RESPONSES_API,
};
use oxap_provider_catalog::{Catalog, EnvironmentValue, Provider, Source, StoredCredential};

use crate::envelope::{Envelope, Ids, CODE_PROVIDER_UNAVAILABLE};
use crate::grants::{Granted, Grants};
use crate::request::{
    parse_model_ref, CreateRequest, ModelRef, CODE_INVALID_REQUEST, CODE_UNSUPPORTED_FEATURE,
};
use crate::state::State;
use crate::usage::CODE_CREDENTIAL_REJECTED;

pub const CODE_MODEL_NOT_FOUND: &str = "model_not_found";
pub const CODE_CREDENTIAL_MISSING: &str = "credential_missing";
pub const CODE_CREDENTIAL_EXPIRED: &str = "credential_expired";
pub(crate) const COPILOT: &str = "github-copilot";
pub(crate) const ANTHROPIC: &str = "anthropic";
pub(crate) const OPENAI: &str = "openai";
pub(crate) const CODEX: &str = "openai-codex";

type StoredLookup = Box<dyn Fn(&str) -> Option<StoredCredential> + Send + Sync>;
pub type OAuthCredential<T = String> =
    Arc<dyn Fn(&str, Option<&str>) -> io::Result<T> + Send + Sync>;
pub type CopilotCredential = OAuthCredential;

#[derive(Default)]
pub struct Runner {
    pub catalog: Catalog,
    pub environment: Vec<EnvironmentValue>,
    pub models: Vec<ListedModel>,
    pub key_refused: Vec<String>,
    pub stored: Option<StoredLookup>,
    pub copilot_credential: Option<CopilotCredential>,
    pub anthropic_credential: Option<OAuthCredential>,
    pub codex_credential: Option<OAuthCredential<(String, Option<String>)>>,
    pub codex_account_id: Option<String>,
    pub codex_version: Option<String>,
    pub reload: Option<Box<dyn Fn() + Send + Sync>>,
    pub ids: Arc<Ids>,
    pub grants: Arc<Grants>,
    pub usage: Arc<Mutex<UsageCache>>,
    pub rates: Arc<RateLimits>,
    pub configured_providers: Vec<String>,
    pub overrides_unreadable: bool,
    pub new_id: Option<Box<dyn Fn() -> String + Send + Sync>>,
    pub now: Option<Arc<dyn Fn() -> i64 + Send + Sync>>,
    pub max_retry_delay_ms: Option<u64>,
    pub max_rate_limit_retries: Option<u32>,
}

pub struct Launch {
    pub state: Arc<Mutex<State>>,
    pub turn: Turn,
}

pub struct Turn {
    pub model: Model,
    pub conversation: Context,
    pub options: StreamOptions,
    pub anthropic: AnthropicOptions,
    pub responses: ResponsesOptions,
    pub key: String,
    pub(crate) stored_oauth: bool,
    pub headers: BTreeMap<String, String>,
    pub session_id: Option<String>,
    pub max_retry_delay_ms: Option<u64>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Failure {
    pub code: &'static str,
    pub message: String,
}

impl Failure {
    pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
        Failure {
            code,
            message: message.into(),
        }
    }
}

impl Runner {
    pub fn create(
        &self,
        request_id: &str,
        request: &CreateRequest,
        emit: &mut dyn FnMut(Envelope),
    ) -> Option<Launch> {
        let mut refusal = State::new(self.ids.clone(), "", &request.model_ref);
        let mut refuse = |code: &str, message: &str| {
            if let Ok(envelope) = refusal.refused(request_id, code, message) {
                emit(envelope);
            }
        };
        let Some(reference) = parse_model_ref(&request.model_ref) else {
            refuse(
                CODE_INVALID_REQUEST,
                "model_ref must be provider_id/wire@model_id",
            );
            return None;
        };
        if !matches!(
            reference.wire.as_str(),
            "openai-completions"
                | "anthropic-messages"
                | "openai-responses"
                | "google-generative-ai"
                | "google-gemini-cli"
                | "ollama"
        ) {
            let message = format!(
                "this endpoint does not serve the {} wire yet",
                reference.wire
            );
            refuse(CODE_UNSUPPORTED_FEATURE, &message);
            return None;
        }
        if reference.wire == "openai-responses"
            && (request.temperature.is_some() || request.tool_choice.is_some())
        {
            refuse(
                CODE_UNSUPPORTED_FEATURE,
                "the openai-responses wire does not carry temperature or tool_choice",
            );
            return None;
        }
        if reference.wire == "ollama" && request.tool_choice.is_some() {
            refuse(
                CODE_UNSUPPORTED_FEATURE,
                "the ollama wire does not carry tool_choice",
            );
            return None;
        }
        let now = self.clock()();
        let granted = match request.credential_ref.as_str() {
            "" => Granted::Unknown,
            credential_ref => self
                .grants
                .lookup(credential_ref, &reference.provider_id, now),
        };
        if granted == Granted::Expired {
            refuse(
                CODE_CREDENTIAL_EXPIRED,
                "the credential this reference names has passed the expiry it was granted with",
            );
            return None;
        }
        let served = self.listed(|model| model.provider == reference.provider_id);
        let awaiting = match granted {
            Granted::Unknown => None,
            _ if served => None,
            _ => self.awaiting(&reference),
        };
        if !served && awaiting.is_none() {
            let (code, message) = self.unserved_refusal(&reference.provider_id);
            refuse(code, message);
            return None;
        }
        let speaks = match &awaiting {
            Some(model) => wire_matches(&reference, model),
            None => self.listed(|model| {
                model.provider == reference.provider_id && wire_matches(&reference, model)
            }),
        };
        if !speaks {
            refuse(
                CODE_INVALID_REQUEST,
                "model_ref names a wire this provider does not speak",
            );
            return None;
        }
        if !request.credential_ref.is_empty()
            && granted == Granted::Unknown
            && !self
                .listed(|model| model.provider == reference.provider_id && allows_anonymous(model))
        {
            refuse(
                CODE_CREDENTIAL_MISSING,
                "credential_ref names no credential this implementation holds",
            );
            return None;
        }
        let prepared = match request.prepare() {
            Ok(prepared) => prepared,
            Err((code, message)) => {
                refuse(code, &message);
                return None;
            }
        };
        let model = awaiting.or_else(|| self.model(&reference));
        if request.max_output_tokens > 0
            && model
                .as_ref()
                .is_some_and(|model| model.api == OPENAI_CODEX_RESPONSES_API)
        {
            refuse(
                CODE_UNSUPPORTED_FEATURE,
                "Codex Responses does not carry max_output_tokens",
            );
            return None;
        }
        let mut state = State::new(self.ids.clone(), &self.new_id(), &request.model_ref);
        emit(state.accepted(request_id, "never").ok()?);
        let mut fail = |state: &mut State, code: &str, message: &str| {
            if let Ok(envelope) = state.failed(code, message) {
                emit(envelope);
            }
        };
        let Some(model) = model else {
            fail(
                &mut state,
                CODE_MODEL_NOT_FOUND,
                "this endpoint serves no such model",
            );
            return None;
        };
        let granted = match granted {
            Granted::Live(key) => Some(key),
            _ => None,
        };
        let mut turn = match self.turn(model, prepared.conversation, granted) {
            Ok(turn) => turn,
            Err(failure) => {
                fail(&mut state, failure.code, &failure.message);
                return None;
            }
        };
        let max_tokens = (request.max_output_tokens > 0)
            .then(|| u32::try_from(request.max_output_tokens).unwrap_or(u32::MAX));
        turn.options = StreamOptions {
            max_tokens,
            temperature: request.temperature,
            tool_choice: prepared.tool_choice.clone(),
            ..StreamOptions::default()
        };
        turn.anthropic = AnthropicOptions {
            max_tokens,
            temperature: request.temperature,
            tool_choice: prepared.tool_choice,
            ..AnthropicOptions::default()
        };
        Some(Launch {
            state: Arc::new(Mutex::new(state)),
            turn,
        })
    }

    pub fn turn(
        &self,
        model: Model,
        conversation: Context,
        key: Option<String>,
    ) -> Result<Turn, Failure> {
        let (key, stored_oauth) = match key {
            Some(key) => (Some(key), false),
            None => self.model_credential(&model),
        };
        if key.is_none() && !allows_anonymous(&model) {
            return Err(Failure::new(
                CODE_CREDENTIAL_MISSING,
                "this provider needs a credential and none resolved",
            ));
        }
        let headers = self
            .catalog
            .resolve_headers(&self.environment, &model.provider)
            .map_err(|missing| Failure::new(CODE_INVALID_REQUEST, missing.to_string()))?;
        Ok(Turn {
            model,
            conversation,
            options: StreamOptions::default(),
            anthropic: AnthropicOptions::default(),
            responses: ResponsesOptions::default(),
            key: key.unwrap_or_default(),
            stored_oauth,
            headers,
            session_id: None,
            max_retry_delay_ms: None,
        })
    }

    fn model_credential(&self, model: &Model) -> (Option<String>, bool) {
        let Some(credential) = self.credential(&model.provider) else {
            return (None, false);
        };
        let oauth = credential.source == Source::OAuth;
        let withheld = oauth
            && matches!(model.provider.as_str(), ANTHROPIC | CODEX)
            && !model
                .base_url
                .as_deref()
                .is_some_and(|url| self.catalog.matches_oauth_base_url(&model.provider, url));
        if withheld {
            return (None, false);
        }
        (Some(credential.key), oauth)
    }

    fn listed(&self, wanted: impl Fn(&Model) -> bool) -> bool {
        self.models.iter().any(|listed| wanted(&listed.model))
    }

    fn model(&self, reference: &ModelRef) -> Option<Model> {
        self.models
            .iter()
            .map(|listed| &listed.model)
            .find(|model| {
                model.provider == reference.provider_id
                    && wire_matches(reference, model)
                    && model.id == reference.model_id
            })
            .cloned()
    }

    fn credential(&self, provider_id: &str) -> Option<oxap_provider_catalog::Credential> {
        let stored = self.stored.as_ref().and_then(|stored| {
            stored(self.catalog.credential_key(provider_id)).or_else(|| stored(provider_id))
        });
        self.catalog
            .lookup_credential(&self.environment, stored.as_ref(), provider_id)
    }

    pub fn usage_providers(&self) -> Vec<&str> {
        let mut ids = Vec::new();
        for id in self
            .models
            .iter()
            .filter(|listed| listed.model.wire().is_some())
            .map(|listed| listed.model.provider.as_str())
            .chain(
                self.catalog
                    .providers
                    .iter()
                    .filter(|row| self.credential(&row.id).is_some())
                    .map(|row| row.id.as_str()),
            )
            .chain(self.configured_providers.iter().map(String::as_str))
        {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        ids
    }

    pub fn usage(
        &self,
        provider_id: &str,
        now: UsageClock,
        fetch: &mut dyn FnMut(&str, &str) -> UsageAnswer,
    ) -> Reading {
        let credential = self.credential(provider_id);
        let key = credential.as_ref().map_or("", |held| held.key.as_str());
        let endpoint_key = credential
            .as_ref()
            .filter(|held| held.source != Source::OAuth && !self.overrides_unreadable);
        let row = self.catalog.provider(provider_id);
        let reading = match (row.filter(|row| row.usage.is_some()), endpoint_key) {
            (Some(row), Some(held)) => self
                .usage
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .query(row, &held.key, &self.environment, now, fetch),
            (row, _) => Reading {
                provider_id: provider_id.to_owned(),
                usage_status: if row.is_some() || matches!(provider_id, OPENAI | ANTHROPIC) {
                    UsageStatus::Unavailable
                } else {
                    UsageStatus::Unsupported
                },
                meters: Vec::new(),
            },
        };
        self.rates.merge(reading, key, self.clock()())
    }

    pub fn granted_usage(
        &self,
        provider_id: &str,
        credential_ref: &str,
    ) -> Result<Reading, Failure> {
        let now = self.clock()();
        let Granted::Live(key) = self.grants.lookup(credential_ref, provider_id, now) else {
            return Err(Failure::new(
                CODE_CREDENTIAL_MISSING,
                "credential_ref names no live grant for this provider",
            ));
        };
        let reading = Reading {
            provider_id: provider_id.to_owned(),
            usage_status: UsageStatus::Unavailable,
            meters: Vec::new(),
        };
        Ok(self.rates.merge(reading, &key, now))
    }

    pub fn grantable(&self, provider_id: &str) -> bool {
        if self.listed(|model| model.provider == provider_id) {
            return true;
        }
        let Some(row) = self.catalog.provider(provider_id) else {
            return false;
        };
        let region = self.catalog.resolve_region(&self.environment, provider_id);
        awaits_credential(row)
            && self
                .catalog
                .base_url(provider_id, row.first_implemented_wire(), &region)
                .is_some()
    }

    fn awaiting(&self, reference: &ModelRef) -> Option<Model> {
        if !self
            .catalog
            .provider(&reference.provider_id)
            .is_some_and(awaits_credential)
        {
            return None;
        }
        let discoverer = Discoverer {
            catalog: &self.catalog,
            environment: &self.environment,
            stored: &|_: &str| None,
            cache: ListingCache::default(),
        };
        let wire = match (reference.provider_id.as_str(), reference.wire.as_str()) {
            (CODEX, OPENAI_RESPONSES_API) => OPENAI_CODEX_RESPONSES_API,
            (_, wire) => wire,
        };
        discoverer
            .catalog_model(&reference.provider_id, wire, &reference.model_id)
            .map(|listed| listed.model)
    }

    fn unserved_refusal(&self, provider_id: &str) -> (&'static str, &'static str) {
        if !self
            .catalog
            .provider(provider_id)
            .is_some_and(awaits_credential)
        {
            return (CODE_MODEL_NOT_FOUND, "no such provider");
        }
        if self.credential(provider_id).is_none() {
            return (
                CODE_CREDENTIAL_MISSING,
                "this provider is served once it has a credential: sign in or set its key",
            );
        }
        if self
            .key_refused
            .iter()
            .any(|refused| refused == provider_id)
        {
            return (
                CODE_CREDENTIAL_REJECTED,
                "the provider refused this key: sign in again or set a new key",
            );
        }
        if let Some(reload) = &self.reload {
            reload();
        }
        (
            CODE_PROVIDER_UNAVAILABLE,
            "this provider has a credential but its models are not loaded: retry after they reload",
        )
    }

    fn new_id(&self) -> String {
        match &self.new_id {
            Some(new_id) => new_id(),
            None => format!(
                "i{}",
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |elapsed| elapsed.as_nanos())
            ),
        }
    }
}

fn wire_matches(reference: &ModelRef, model: &Model) -> bool {
    model.api == reference.wire
        || (matches!(
            model.api.as_str(),
            AZURE_OPENAI_RESPONSES_API | OPENAI_CODEX_RESPONSES_API
        ) && reference.wire == OPENAI_RESPONSES_API)
}

fn awaits_credential(row: &Provider) -> bool {
    !row.auth.iter().any(|kind| kind == "none") && !row.first_implemented_wire().is_empty()
}
