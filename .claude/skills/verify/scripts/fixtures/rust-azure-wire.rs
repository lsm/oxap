use std::io;
use std::sync::Arc;

use oxap_inference_serve::Runner;
use oxap_provider::{ListedModel, Model, AZURE_OPENAI_RESPONSES_API};
use oxap_provider_catalog::{Catalog, StoredCredential};
use oxap_serve::provider::ProviderStdio;

fn main() {
    let base_url = std::env::args().nth(1).expect("loopback URL");
    let runner = Runner {
        catalog: Catalog::embedded().clone(),
        models: vec![ListedModel {
            model: Model {
                id: "fixture-deployment".into(),
                api: AZURE_OPENAI_RESPONSES_API.into(),
                provider: "azure".into(),
                base_url: Some(base_url),
                ..Model::default()
            },
            name: "Fixture Deployment".into(),
            context_window: 128_000,
            image_input: false,
            discovered: false,
            published: Default::default(),
        }],
        stored: Some(Box::new(|id| {
            (id == "azure").then(|| StoredCredential {
                api_key: Some("fixture-credential".into()),
                oauth_access: None,
            })
        })),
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
