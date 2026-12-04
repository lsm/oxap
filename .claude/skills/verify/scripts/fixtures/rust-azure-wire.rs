use std::io;
use std::sync::Arc;

use oxap_auth::{codex, AuthStore, ProviderAuth, RefreshLock, TokenTransport};
use oxap_inference_serve::Runner;
use oxap_provider::{ListedModel, Model, AZURE_OPENAI_RESPONSES_API, OPENAI_CODEX_RESPONSES_API};
use oxap_provider_catalog::{Catalog, StoredCredential};
use oxap_serve::provider::ProviderStdio;

struct TokenExchange;

impl TokenTransport for TokenExchange {
    fn post(&self, _: &str, _: &str, body: &str) -> io::Result<(u16, String)> {
        assert!(body.contains("\"refresh_token\":\"fixture-refresh\""));
        Ok((200, r#"{"access_token":"fixture-credential","expires_in":3600,"account_id":"fixture-account"}"#.into()))
    }
}

fn main() {
    let base_url = std::env::args().nth(1).expect("loopback URL");
    let mode = std::env::args().nth(2).unwrap_or_default();
    let codex = mode.starts_with("codex");
    let rejected = mode == "codex-rejected";
    let access = if rejected {
        "fixture-rejected"
    } else {
        "fixture-expired"
    };
    let home = std::env::current_dir().expect("isolated home");
    let (provider, api) = if codex {
        ("openai-codex", OPENAI_CODEX_RESPONSES_API)
    } else {
        ("azure", AZURE_OPENAI_RESPONSES_API)
    };
    let mut catalog = Catalog::embedded().clone();
    if codex {
        let row = catalog
            .providers
            .iter_mut()
            .find(|row| row.id == provider)
            .unwrap();
        row.endpoints[0].base_url.clone_from(&base_url);
        if mode != "codex-withheld" {
            row.oauth_origin.as_mut().unwrap().exact = vec![base_url.clone()];
        }
    }
    let mut runner = Runner {
        catalog,
        models: vec![ListedModel {
            model: Model {
                id: "fixture-deployment".into(),
                api: api.into(),
                provider: provider.into(),
                base_url: Some(base_url),
                ..Model::default()
            },
            name: "Fixture Deployment".into(),
            context_window: 128_000,
            image_input: false,
            discovered: false,
            published: Default::default(),
        }],
        stored: Some(Box::new(move |id| {
            (id == provider).then(|| StoredCredential {
                api_key: (!codex).then(|| "fixture-credential".into()),
                oauth_access: codex.then(|| access.into()),
            })
        })),
        codex_account_id: codex.then(|| "fixture-old-account".into()),
        codex_version: codex.then(|| codex::client_version(&home)).flatten(),
        ..Runner::default()
    };
    if mode == "codex-granted" {
        runner.models.clear();
        assert_eq!(
            runner
                .grants
                .bind(provider, "fixture-credential".into(), i64::MAX),
            "grant:openai-codex:1"
        );
    }
    if mode == "codex" || rejected || mode == "codex-imported" {
        if mode != "codex-imported" {
            let mut store = AuthStore::default();
            store.providers.insert(
                provider.into(),
                ProviderAuth::OAuth {
                    access: access.into(),
                    refresh: "fixture-refresh".into(),
                    expires: if rejected { i64::MAX } else { 0 },
                    provider_data: Some(r#"{"account_id":"fixture-old-account"}"#.into()),
                },
            );
            store.save_file(&home).expect("save fixture login");
        }
        let renewal = RefreshLock::default();
        runner.codex_credential = Some(Arc::new(move |_, rejected| {
            let auth = renewal
                .oauth_for_inference(
                    &home,
                    "fixture-codex-wire",
                    provider,
                    rejected,
                    |_| true,
                    |token, data| codex::refresh(&TokenExchange, token, data),
                )
                .map_err(io::Error::other)?;
            let account = codex::stored_account_id(&auth);
            let ProviderAuth::OAuth { access, .. } = auth else {
                unreachable!();
            };
            Ok((access, account))
        }));
    }
    ProviderStdio::default()
        .serve(
            Arc::new(runner),
            io::BufReader::new(io::stdin()),
            io::stdout(),
        )
        .expect("provider stdio");
}
