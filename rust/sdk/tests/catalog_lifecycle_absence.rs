mod common;

use oxap_sdk::{ListModelsRequest, ModelLifecycle};

async fn oxap_list(
    shape: &str,
    include_deprecated: Option<bool>,
) -> Vec<oxap_sdk::ModelDescriptor> {
    let client = oxap_client(shape).await;
    client
        .models()
        .list(ListModelsRequest {
            include_deprecated,
            ..ListModelsRequest::default()
        })
        .await
        .expect("the OXAP path lists")
        .models
}

#[tokio::test]
async fn the_oxap_filter_drops_only_a_stated_deprecated_lifecycle() {
    for retained in [
        oxap_list("absent-lifecycle", None).await,
        oxap_list("absent-lifecycle", Some(false)).await,
        oxap_list("stable", None).await,
        oxap_list("preview-lifecycle", None).await,
    ] {
        assert!(
            !retained.is_empty(),
            "a model that stated stable, preview or nothing must stay in the listing"
        );
    }

    assert!(
        oxap_list("deprecated-lifecycle", None).await.is_empty(),
        "a stated deprecated lifecycle is dropped by default"
    );
    assert!(
        oxap_list("deprecated-lifecycle", Some(false))
            .await
            .is_empty(),
        "and dropped again when the request says not to include them"
    );
    assert!(
        !oxap_list("deprecated-lifecycle", Some(true))
            .await
            .is_empty(),
        "and kept when the request asks for deprecated models"
    );
}

async fn oxap_client(shape: &str) -> oxap_sdk::Client {
    let binary = std::path::PathBuf::from(env!("CARGO_BIN_EXE_oxap-protocol-fake"));
    oxap_sdk::ClientBuilder::new()
        .command(binary)
        .args([format!("--catalog-shape={shape}")])
        .env_clear()
        .handshake_timeout(std::time::Duration::from_millis(2_000))
        .response_timeout(std::time::Duration::from_millis(2_000))
        .frame_timeout(std::time::Duration::from_millis(2_000))
        .connect()
        .await
        .expect("the OXAP fake connects")
}

#[tokio::test]
async fn the_oxap_path_keeps_a_stated_lifecycle_and_refuses_a_null_one() {
    let client = oxap_client("stable").await;
    let listed = client
        .models()
        .list(ListModelsRequest::default())
        .await
        .expect("the OXAP path lists");
    assert_eq!(listed.models[0].lifecycle, Some(ModelLifecycle::Stable));

    let absent = oxap_client("absent-lifecycle").await;
    let listed = absent
        .models()
        .list(ListModelsRequest::default())
        .await
        .expect("an omitted lifecycle decodes on the OXAP path as unknown");
    assert_eq!(listed.models[0].lifecycle, None);

    for (shape, what) in [
        ("null-lifecycle", "a present null"),
        ("invented-lifecycle", "an invented literal"),
    ] {
        let client = oxap_client(shape).await;
        let refused = client.models().list(ListModelsRequest::default()).await;
        assert!(
            refused.is_err(),
            "{what} lifecycle must be refused on the OXAP path, not defaulted"
        );
    }
}
