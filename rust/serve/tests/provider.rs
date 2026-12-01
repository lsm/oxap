use oxap_inference_serve::{Runner, PROFILE, PROTOCOL, VERSION};
use oxap_serve::provider::serve_provider;
use serde_json::{json, Value};

fn line(kind: &str, id: &str, payload: Value) -> String {
    json!({"protocol": PROTOCOL, "version": VERSION, "profile": PROFILE, "type": kind, "id": id, "payload": payload})
        .to_string()
}

fn served(input: &[String]) -> Vec<Value> {
    let mut output = Vec::new();
    let joined = input.join("\n") + "\n";
    serve_provider(&Runner::default(), joined.as_bytes(), &mut output).unwrap();
    String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn answer(envelope: &Value) -> (&str, &str, &str, &str) {
    let payload = &envelope["payload"];
    (
        envelope["type"].as_str().unwrap(),
        envelope["in_reply_to"].as_str().unwrap_or(""),
        payload["error"]["code"].as_str().unwrap(),
        envelope["profile"].as_str().unwrap(),
    )
}

#[test]
fn each_request_line_is_answered_once_in_order_and_blank_lines_are_skipped() {
    let mut wrong_profile: Value =
        serde_json::from_str(&line("inference.create.request", "p1", json!({}))).unwrap();
    wrong_profile["profile"] = json!("agent-control-core");
    let mut old_version: Value =
        serde_json::from_str(&line("inference.create.request", "v1", json!({}))).unwrap();
    old_version["version"] = json!("0.0");
    let input = [
        "not json".to_owned(),
        String::new(),
        wrong_profile.to_string(),
        old_version.to_string(),
        line("inference.cancel.request", "x1", json!({})),
        line("inference.create.request", "b1", json!({"messages": 3})),
        line(
            "inference.create.request",
            "c1",
            json!({"model_ref": "no-slash", "messages": [{"role": "user", "content": "hi"}]}),
        ),
        line(
            "inference.create.request",
            "",
            json!({"model_ref": "no-slash", "messages": [{"role": "user", "content": "hi"}]}),
        ),
    ];
    let answers = served(&input);
    let seen: Vec<_> = answers.iter().map(answer).collect();
    assert_eq!(
        seen,
        vec![
            ("error", "", "protocol_violation", PROFILE),
            ("error", "p1", "protocol_violation", PROFILE),
            ("error", "v1", "unsupported_version", PROFILE),
            ("error", "x1", "invalid_request", PROFILE),
            ("error", "b1", "invalid_request", PROFILE),
            (
                "inference.create.response",
                "c1",
                "invalid_request",
                PROFILE
            ),
            ("error", "", "invalid_request", PROFILE),
        ]
    );
    assert!(answers[6].get("in_reply_to").is_none());
    assert_eq!(answers[0]["payload"]["protocol_versions"], json!([VERSION]));
    assert_eq!(answers[5]["payload"]["accepted"], json!(false));
    let ids: std::collections::BTreeSet<_> = answers
        .iter()
        .map(|envelope| envelope["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), answers.len());
}

#[test]
fn a_line_over_the_frame_limit_is_refused_and_ends_the_stream() {
    let oversized = vec![b'a'; oxap_serve::endpoint::DEFAULT_FRAME_LIMIT + 1];
    let mut output = Vec::new();
    let served = serve_provider(&Runner::default(), oversized.as_slice(), &mut output);
    assert!(matches!(
        served,
        Err(oxap_serve::endpoint::EndpointError::FrameTooLarge(_))
    ));
    let answers: Vec<Value> = String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(answers.len(), 1);
    assert_eq!(
        answer(&answers[0]),
        ("error", "", "invalid_request", PROFILE)
    );
}
