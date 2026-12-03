use std::io;
use std::sync::Arc;

use oxap_inference_serve::Runner;
use oxap_provider::{ListedModel, Model};
use oxap_provider_catalog::{Catalog, StoredCredential};
use oxap_serve::provider::ProviderStdio;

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
    let runner = Runner {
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
    ProviderStdio::default()
        .serve(
            Arc::new(runner),
            io::BufReader::new(io::stdin()),
            io::stdout(),
        )
        .expect("provider stdio");
}
