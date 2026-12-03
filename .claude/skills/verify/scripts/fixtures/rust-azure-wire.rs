use std::io;
use std::sync::Arc;

use oxap_inference_serve::Runner;
use oxap_provider::{ListedModel, Model, AZURE_OPENAI_RESPONSES_API, OPENAI_CODEX_RESPONSES_API};
use oxap_provider_catalog::{Catalog, StoredCredential};
use oxap_serve::provider::ProviderStdio;

fn main() {
    let base_url = std::env::args().nth(1).expect("loopback URL");
    let mode = std::env::args().nth(2).unwrap_or_default();
    let codex = mode.starts_with("codex");
    let (provider, api) = if codex {
        ("openai-codex", OPENAI_CODEX_RESPONSES_API)
    } else {
        ("azure", AZURE_OPENAI_RESPONSES_API)
    };
    let mut catalog = Catalog::embedded().clone();
    if mode == "codex" {
        let row = catalog
            .providers
            .iter_mut()
            .find(|row| row.id == provider)
            .unwrap();
        row.oauth_origin.as_mut().unwrap().exact = vec![base_url.clone()];
    }
    let runner = Runner {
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
                oauth_access: codex.then(|| "fixture-credential".into()),
            })
        })),
        codex_account_id: codex.then(|| "fixture-account".into()),
        ..Runner::default()
    };
    ProviderStdio::default()
        .serve(
            Arc::new(runner),
            io::BufReader::new(io::stdin()),
            io::stdout(),
        )
        .expect("provider stdio");
}
