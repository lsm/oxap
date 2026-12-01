use oxap_provider::{ollama_request_url, parse_ollama_line, Model, OllamaToolCall, StopReason};
use oxap_provider_catalog::EnvironmentValue;

fn model(base_url: Option<&str>) -> Model {
    Model {
        id: "llama3.2".into(),
        api: "ollama".into(),
        provider: "ollama".into(),
        base_url: base_url.map(Into::into),
        ..Model::default()
    }
}

fn env(value: &str) -> Vec<EnvironmentValue> {
    vec![EnvironmentValue::new("OLLAMA_BASE_URL", value)]
}

#[test]
fn the_request_url_drops_a_trailing_slash_and_keeps_a_suffix_already_present() {
    for (base, want) in [
        ("http://localhost:11434", "http://localhost:11434/api/chat"),
        ("http://localhost:11434/", "http://localhost:11434/api/chat"),
        (
            "http://localhost:11434///",
            "http://localhost:11434/api/chat",
        ),
        (
            "http://localhost:11434/api/chat",
            "http://localhost:11434/api/chat",
        ),
        (
            "http://localhost:11434/api/chat/",
            "http://localhost:11434/api/chat",
        ),
    ] {
        assert_eq!(
            ollama_request_url(&model(Some(base)), &[], ""),
            want,
            "{base}"
        );
    }
}

#[test]
fn the_model_base_url_wins_then_the_environment_then_the_cloud_with_a_key_then_local() {
    assert_eq!(
        ollama_request_url(
            &model(Some("http://gpu:9000")),
            &env("http://env:8000"),
            "key"
        ),
        "http://gpu:9000/api/chat"
    );
    assert_eq!(
        ollama_request_url(&model(None), &env("http://env:8000/"), "key"),
        "http://env:8000/api/chat"
    );
    assert_eq!(
        ollama_request_url(&model(Some("")), &env(""), "key"),
        "https://ollama.com/api/chat"
    );
    assert_eq!(
        ollama_request_url(&model(Some("")), &env(""), ""),
        "http://127.0.0.1:11434/api/chat"
    );
}

#[test]
fn a_text_line_carries_its_content_and_no_calls() {
    let line = parse_ollama_line(
        r#"{"message":{"role":"assistant","content":"Hello world"},"done":false}"#,
    )
    .unwrap();
    assert_eq!(line.text.as_deref(), Some("Hello world"));
    assert!(line.tool_calls.is_empty());
    assert_eq!(line.stop_reason(), None);
}

#[test]
fn the_final_line_carries_usage_and_the_stop_reason() {
    let line = parse_ollama_line(
        r#"{"message":{"role":"assistant","content":"test"},"done":true,"prompt_eval_count":10,"eval_count":5,"done_reason":"length"}"#,
    )
    .unwrap();
    assert_eq!(line.text.as_deref(), Some("test"));
    assert_eq!((line.input_tokens, line.output_tokens), (10, 5));
    assert_eq!(line.done_reason.as_deref(), Some("length"));
    assert_eq!(line.stop_reason(), Some(StopReason::Length));

    let stop = parse_ollama_line(r#"{"done":true,"done_reason":"stop"}"#).unwrap();
    assert_eq!(stop.stop_reason(), Some(StopReason::Stop));
    let other = parse_ollama_line(r#"{"done":true,"done_reason":"load"}"#).unwrap();
    assert_eq!(other.stop_reason(), None);
}

#[test]
fn tool_calls_keep_their_arguments_as_json_text_in_order() {
    let line = parse_ollama_line(
        r#"{"model":"llama3.2","message":{"role":"assistant","content":"Let me help you.","tool_calls":[{"function":{"name":"execute","arguments":{"options":{"verbose":true,"timeout":30},"command":"echo hello"}}},{"function":{"name":"multi_cmd","arguments":{"commands":["ls","pwd"]}}},{"function":{"name":"no_args","arguments":{}}},{"function":{"name":"bare"}}]},"done":true}"#,
    )
    .unwrap();
    assert_eq!(line.text.as_deref(), Some("Let me help you."));
    let call = |name: &str, arguments: &str| OllamaToolCall {
        name: name.into(),
        arguments: arguments.into(),
    };
    assert_eq!(
        line.tool_calls,
        vec![
            call(
                "execute",
                r#"{"options":{"verbose":true,"timeout":30},"command":"echo hello"}"#
            ),
            call("multi_cmd", r#"{"commands":["ls","pwd"]}"#),
            call("no_args", "{}"),
            call("bare", "{}"),
        ]
    );
}

#[test]
fn an_empty_content_is_no_text() {
    let line = parse_ollama_line(r#"{"message":{"role":"assistant","content":""}}"#).unwrap();
    assert_eq!(line.text, None);
}

#[test]
fn a_blank_malformed_or_non_object_line_is_skipped() {
    for raw in ["", "{\"message\":", "[1,2]", "\"done\""] {
        assert_eq!(parse_ollama_line(raw), None, "{raw}");
    }
}
