use std::collections::HashMap;

use oxap_provider::{
    build_google_body, google_thinking_config, Context, Message, Model, StreamOptions, UserContent,
    GOOGLE_GENERATIVE_API,
};
use serde_json::{json, Value};

fn model(id: &str, reasoning: bool) -> Model {
    Model {
        id: id.into(),
        name: id.into(),
        api: GOOGLE_GENERATIVE_API.into(),
        provider: "google".into(),
        reasoning,
        max_tokens: 16,
        ..Model::default()
    }
}

fn thinking(id: &str, level: &str) -> Option<Value> {
    google_thinking_config(&model(id, true), level, None)
}

#[test]
fn a_gemini_3_model_sends_a_thinking_level_and_pro_collapses_to_low_or_high() {
    let flash: Vec<_> = ["off", "minimal", "low", "medium", "high", "xhigh", "max"]
        .iter()
        .map(|level| thinking("gemini-3-flash-preview", level).unwrap()["thinkingLevel"].clone())
        .collect();
    assert_eq!(
        flash,
        ["NONE", "MINIMAL", "LOW", "MEDIUM", "HIGH", "HIGH", "HIGH"].map(|l| json!(l))
    );
    let pro: Vec<_> = ["off", "minimal", "low", "medium", "high", "xhigh", "max"]
        .iter()
        .map(|level| thinking("gemini-3-pro-preview", level).unwrap()["thinkingLevel"].clone())
        .collect();
    assert_eq!(
        pro,
        ["NONE", "LOW", "LOW", "HIGH", "HIGH", "HIGH", "HIGH"].map(|l| json!(l))
    );
    assert_eq!(
        thinking("gemini-3-pro-preview", "low"),
        Some(json!({"includeThoughts": true, "thinkingLevel": "LOW"}))
    );
}

#[test]
fn a_gemini_2_5_model_sends_its_default_budget_for_the_level() {
    let budget = |id: &str, level: &str| thinking(id, level).unwrap()["thinkingBudget"].clone();
    let levels = ["minimal", "low", "medium", "high", "xhigh", "max"];
    let pro: Vec<_> = levels.iter().map(|l| budget("gemini-2.5-pro", l)).collect();
    assert_eq!(
        pro,
        [128, 2048, 8192, 32768, 32768, 32768].map(|b| json!(b))
    );
    let flash: Vec<_> = levels
        .iter()
        .map(|l| budget("gemini-2.5-flash", l))
        .collect();
    assert_eq!(
        flash,
        [128, 2048, 8192, 24576, 24576, 24576].map(|b| json!(b))
    );
    assert_eq!(
        thinking("gemini-2.5-flash", "off"),
        Some(json!({"includeThoughts": true}))
    );
    assert_eq!(
        thinking("gemini-2.0-flash", "high"),
        Some(json!({"includeThoughts": true}))
    );
}

#[test]
fn caller_budgets_replace_the_defaults_and_a_level_they_omit_sends_none() {
    let budgets = HashMap::from([("low".to_owned(), 777)]);
    let config =
        |level: &str| google_thinking_config(&model("gemini-2.5-pro", true), level, Some(&budgets));
    assert_eq!(
        config("low"),
        Some(json!({"includeThoughts": true, "thinkingBudget": 777}))
    );
    assert_eq!(config("high"), Some(json!({"includeThoughts": true})));
}

#[test]
fn no_thinking_is_sent_without_a_reasoning_model_or_a_known_level() {
    assert_eq!(
        google_thinking_config(&model("gemini-2.5-pro", false), "high", None),
        None
    );
    assert_eq!(thinking("gemini-2.5-pro", ""), None);
    assert_eq!(thinking("gemini-2.5-pro", "extreme"), None);
}

#[test]
fn the_body_carries_the_reasoning_effort_as_generation_thinking_config() {
    let context = Context {
        messages: vec![Message::User(UserContent::Text("hi".into()))],
        ..Context::default()
    };
    let options = StreamOptions {
        reasoning_effort: Some("medium".into()),
        ..StreamOptions::default()
    };
    let body = build_google_body(&model("gemini-2.5-flash", true), &context, &options);
    assert_eq!(
        body["generationConfig"],
        json!({
            "maxOutputTokens": 16,
            "thinkingConfig": {"includeThoughts": true, "thinkingBudget": 8192},
        })
    );
    assert!(body.get("thinkingConfig").is_none());
    let plain = build_google_body(
        &model("gemini-2.5-flash", true),
        &context,
        &StreamOptions::default(),
    );
    assert_eq!(plain["generationConfig"], json!({"maxOutputTokens": 16}));
}
