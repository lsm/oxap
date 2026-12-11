use futures::executor::block_on;
use oxap_adapter::{OpenRequest, SubmitRequest};
use oxap_protocol::{
    Message, MessageContent, MessageRole, MessageSubmitRequest, RequestedDeliveryMode, RunId,
};
use oxap_serve::{tagged_ids, Hub, Registry, RegistryOptions};

fn first_run(config: &std::path::Path) -> RunId {
    let registry = Registry::load_with(
        config,
        |_| None,
        RegistryOptions {
            ids: Some(tagged_ids()),
            ..RegistryOptions::default()
        },
    )
    .unwrap();
    let hub = Hub::new(registry);
    let session = block_on(hub.open(
        "configured",
        OpenRequest {
            session_id: "same-session".into(),
            ..OpenRequest::default()
        },
    ))
    .unwrap()
    .session;
    block_on(session.submit(SubmitRequest {
        request: MessageSubmitRequest {
            session_id: "same-session".into(),
            delivery: RequestedDeliveryMode::AUTO,
            messages: vec![Message {
                role: MessageRole::USER,
                content: MessageContent::from_text("x"),
                ..Message::default()
            }],
            ..MessageSubmitRequest::default()
        },
        ..SubmitRequest::default()
    }))
    .unwrap()
    .run_id
    .unwrap()
}

#[test]
fn two_hub_starts_with_tagged_ids_issue_different_run_ids_for_the_same_session() {
    let directory = std::env::temp_dir().join(format!("oxap-run-ids-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let config = directory.join("registry.json");
    std::fs::write(&config, r#"{"adapters":{"configured":{"type":"memory"}}}"#).unwrap();
    let before = first_run(&config);
    let after = first_run(&config);
    std::fs::remove_dir_all(&directory).unwrap();
    assert_ne!(
        before, after,
        "both starts issued {before:?}, want a restarted hub never to reuse a run id"
    );
}

#[test]
fn tagged_opencode_message_ids_match_opencodes_message_grammar_and_differ_across_starts() {
    let before = tagged_ids().new_id("opencode-message");
    let after = tagged_ids().new_id("opencode-message");
    for id in [&before, &after] {
        assert!(
            id.strip_prefix("msg_").is_some_and(|rest| !rest.is_empty()
                && rest
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')),
            "opencode message id {id:?}, want one opencode accepts as a message id"
        );
    }
    assert_ne!(
        before, after,
        "both starts issued {before}, want a restarted hub never to reuse an opencode message id"
    );
}
