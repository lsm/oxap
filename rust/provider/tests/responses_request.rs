use oxap_provider::{build_responses_headers, responses_request_url, Model};

fn model(provider: &str, api: &str, base_url: &str) -> Model {
    Model {
        id: "gpt-5".into(),
        provider: provider.into(),
        api: api.into(),
        base_url: Some(base_url.into()),
        ..Model::default()
    }
}

fn values(headers: &[(String, String)], name: &str) -> Vec<String> {
    headers
        .iter()
        .filter(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.clone())
        .collect()
}

#[test]
fn the_request_urls_drop_a_trailing_slash_and_keep_a_suffix_already_present() {
    let cases = [
        (
            "openai-responses",
            "https://api.openai.com",
            "https://api.openai.com/v1/responses",
        ),
        (
            "openai-responses",
            "https://api.openai.com/",
            "https://api.openai.com/v1/responses",
        ),
        (
            "openai-responses",
            "https://api.openai.com///",
            "https://api.openai.com/v1/responses",
        ),
        (
            "openai-responses",
            "https://api.openai.com/v1/responses",
            "https://api.openai.com/v1/responses",
        ),
        (
            "openai-responses",
            "https://api.openai.com/v1/responses/",
            "https://api.openai.com/v1/responses",
        ),
        (
            "openai-codex-responses",
            "https://chatgpt.com/backend-api/codex",
            "https://chatgpt.com/backend-api/codex/responses",
        ),
        (
            "openai-codex-responses",
            "https://chatgpt.com/backend-api/codex/",
            "https://chatgpt.com/backend-api/codex/responses",
        ),
        (
            "openai-codex-responses",
            "https://chatgpt.com/backend-api/codex/responses",
            "https://chatgpt.com/backend-api/codex/responses",
        ),
        (
            "openai-codex-responses",
            "https://chatgpt.com/backend-api/codex/responses/",
            "https://chatgpt.com/backend-api/codex/responses",
        ),
    ];
    for (api, base, want) in cases {
        assert_eq!(
            responses_request_url(&model("openai", api, base)).as_deref(),
            Some(want),
            "{api} {base}"
        );
    }
}

#[test]
fn a_base_ending_in_v1_or_a_versioned_catalog_endpoint_is_not_given_a_second_v1() {
    let cases = [
        (
            "openai",
            "https://proxy.example/v1",
            "https://proxy.example/v1/responses",
        ),
        (
            "openai",
            "https://proxy.example/v1/",
            "https://proxy.example/v1/responses",
        ),
        (
            "opencode-go",
            "https://opencode.ai/inference/go/v1",
            "https://opencode.ai/inference/go/v1/responses",
        ),
        (
            "openai",
            "https://proxy.example/api",
            "https://proxy.example/api/v1/responses",
        ),
    ];
    for (provider, base, want) in cases {
        assert_eq!(
            responses_request_url(&model(provider, "openai-responses", base)).as_deref(),
            Some(want),
            "{provider} {base}"
        );
    }
}

#[test]
fn a_key_goes_out_as_a_bearer_with_a_json_content_type() {
    let out = build_responses_headers(
        &model("openai", "openai-responses", "https://api.openai.com"),
        "sk-test",
        None,
        &[],
        "oapx/1.0",
    );
    assert_eq!(
        out,
        [
            ("authorization".to_owned(), "Bearer sk-test".to_owned()),
            ("content-type".to_owned(), "application/json".to_owned()),
        ]
    );
}

#[test]
fn an_empty_key_sends_no_authorization() {
    let out = build_responses_headers(
        &model("ollama", "openai-responses", "http://127.0.0.1:11434"),
        "",
        None,
        &[],
        "oapx/1.0",
    );
    assert!(values(&out, "authorization").is_empty());
    assert_eq!(values(&out, "content-type"), ["application/json"]);
}

#[test]
fn an_opencode_go_request_names_its_session_and_identifies_oapx_and_a_zen_one_does_neither() {
    let go = model(
        "opencode-go",
        "openai-responses",
        "https://opencode.ai/inference/go/v1",
    );
    let out = build_responses_headers(&go, "k", Some("ses-go-1"), &[], "oapx/1.0");
    assert_eq!(values(&out, "x-opencode-session"), ["ses-go-1"]);
    assert_eq!(values(&out, "user-agent"), ["oapx/1.0"]);

    let zen = model(
        "opencode-zen",
        "openai-responses",
        "https://opencode.ai/zen/v1",
    );
    let out = build_responses_headers(&zen, "k", Some("ses-zen-1"), &[], "oapx/1.0");
    assert!(values(&out, "x-opencode-session").is_empty());
    assert!(values(&out, "user-agent").is_empty());
}

#[test]
fn a_session_header_endpoint_without_a_conversation_still_identifies_oapx() {
    let go = model(
        "opencode-go",
        "openai-responses",
        "https://opencode.ai/inference/go/v1",
    );
    let out = build_responses_headers(&go, "k", None, &[], "oapx/1.0");
    assert!(values(&out, "x-opencode-session").is_empty());
    assert_eq!(values(&out, "user-agent"), ["oapx/1.0"]);
}

#[test]
fn a_model_header_is_added_only_when_no_header_of_that_name_is_set() {
    let extra = [
        ("Content-Type".to_owned(), "text/plain".to_owned()),
        ("X-Extra".to_owned(), "1".to_owned()),
    ];
    let out = build_responses_headers(
        &model("openai", "openai-responses", "https://api.openai.com"),
        "k",
        None,
        &extra,
        "oapx/1.0",
    );
    assert_eq!(values(&out, "content-type"), ["application/json"]);
    assert_eq!(values(&out, "x-extra"), ["1"]);
}
