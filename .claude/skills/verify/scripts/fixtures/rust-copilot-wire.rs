use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use oxap_auth::{copilot, AuthStore, ProviderAuth, RefreshLock};
use oxap_inference_serve::Runner;
use oxap_provider::{ListedModel, Model};
use oxap_provider_catalog::{Catalog, StoredCredential};
use oxap_serve::provider::ProviderStdio;

struct TokenEndpoint {
    calls: AtomicUsize,
    refuse: bool,
}

impl copilot::CopilotTransport for TokenEndpoint {
    fn post(&self, _: &str, _: &[(&str, &str)], _: &str) -> io::Result<(u16, String)> {
        unreachable!()
    }

    fn get(&self, url: &str, headers: &[(&str, &str)]) -> io::Result<(u16, String)> {
        assert_eq!(url, "https://api.github.com/copilot_internal/v2/token");
        assert!(headers.contains(&("authorization", "Bearer fixture-github")));
        self.calls.fetch_add(1, Ordering::Relaxed);
        if self.refuse {
            return Ok((403, String::new()));
        }
        Ok((
            200,
            r#"{"token":"fixture-renewed","expires_at":4102444800}"#.into(),
        ))
    }
}

fn renewal_runner(runner: &mut Runner, mode: &str, data: &str) -> (PathBuf, Arc<TokenEndpoint>) {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    let mut store = AuthStore::default();
    store.providers.insert(
        "github-copilot".into(),
        ProviderAuth::OAuth {
            refresh: "fixture-github".into(),
            access: "fixture-credential".into(),
            expires: if mode == "expired" || mode == "expired-failure" {
                0
            } else {
                4_102_444_800_000
            },
            provider_data: Some(data.into()),
        },
    );
    store.save_file(&home).expect("write isolated sign-in");
    let endpoint = Arc::new(TokenEndpoint {
        calls: AtomicUsize::new(0),
        refuse: mode.ends_with("failure"),
    });
    let resolve = endpoint.clone();
    let path = home.clone();
    let lock = RefreshLock::default();
    runner.copilot_credential = Some(Arc::new(move |url, rejected| {
        lock.access_for_inference(
            &path,
            "fixture",
            "github-copilot",
            rejected,
            |data| copilot::allows_inference_url(data, url),
            |token, data| copilot::refresh(resolve.as_ref(), token, data),
        )
        .map_err(io::Error::other)
    }));
    (home, endpoint)
}

fn main() {
    let base_url = std::env::args().nth(1).expect("loopback URL");
    let models = ["github-copilot", "deepseek"]
        .into_iter()
        .map(|provider| ListedModel {
            model: Model {
                id: "fixture-model".into(),
                api: "openai-completions".into(),
                provider: provider.into(),
                base_url: Some(base_url.clone()),
                ..Model::default()
            },
            name: "Fixture Model".into(),
            context_window: 128_000,
            image_input: false,
            discovered: false,
            published: Default::default(),
        })
        .collect();
    let mut runner = Runner {
        catalog: Catalog::embedded().clone(),
        models,
        stored: Some(Box::new(|id| match id {
            "github-copilot" => Some(StoredCredential {
                api_key: None,
                oauth_access: Some("fixture-credential".into()),
            }),
            "deepseek" => Some(StoredCredential {
                api_key: Some("fixture-credential".into()),
                oauth_access: None,
            }),
            _ => None,
        })),
        max_retry_delay_ms: Some(0),
        ..Runner::default()
    };
    let data = format!(r#"{{"baseUrl":"{base_url}","models":["fixture-model"]}}"#);
    let renewal = std::env::args()
        .nth(2)
        .map(|mode| renewal_runner(&mut runner, &mode, &data));
    ProviderStdio::default()
        .serve(
            Arc::new(runner),
            io::BufReader::new(io::stdin()),
            io::stdout(),
        )
        .expect("provider stdio");
    if let Some((home, endpoint)) = renewal {
        let store = AuthStore::load_file(&home).expect("read isolated sign-in");
        assert!(matches!(
            &store.providers["github-copilot"],
            ProviderAuth::OAuth { refresh, provider_data: Some(saved), .. }
                if refresh == "fixture-github" && saved == &data
        ));
        let renewed = matches!(
            &store.providers["github-copilot"],
            ProviderAuth::OAuth { access, .. } if access == "fixture-renewed"
        );
        eprintln!(
            "exchanges={} persisted_renewal={renewed}",
            endpoint.calls.load(Ordering::Relaxed)
        );
    }
}
