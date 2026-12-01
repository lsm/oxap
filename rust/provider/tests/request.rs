use oxap_provider::{
    build_openai_body, CompatOptions, ContentPart, Context, ImagePart, Message, Model,
    StreamOptions, TextPart, Tool, ToolChoice, UserContent,
};
use serde_json::{json, Value};

fn openai_model() -> Model {
    Model {
        id: "gpt-4o".into(),
        api: "openai-completions".into(),
        provider: "openai".into(),
        base_url: Some("https://api.openai.com".into()),
        compat: Some(CompatOptions::default()),
        max_tokens: 100,
        ..Model::default()
    }
}

fn loopback_model() -> Model {
    Model {
        id: "local-model".into(),
        provider: "local".into(),
        base_url: Some("http://127.0.0.1:8080/v1".into()),
        ..openai_model()
    }
}

fn deepseek_model() -> Model {
    Model {
        base_url: Some("https://api.deepseek.com".into()),
        ..loopback_model()
    }
}

fn with_compat(model: Model, compat: CompatOptions) -> Model {
    Model {
        compat: Some(compat),
        ..model
    }
}

fn text(t: &str) -> ContentPart {
    ContentPart::Text(TextPart { text: t.into() })
}

fn image() -> ContentPart {
    ContentPart::Image(ImagePart {
        data: "aGk=".into(),
        media_type: "image/png".into(),
    })
}

fn user(t: &str) -> Message {
    Message::User(UserContent::Text(t.into()))
}

fn tool() -> Tool {
    Tool {
        name: "read".into(),
        description: "read a file".into(),
        parameters: json!({"type": "object"}),
    }
}

fn body(model: &Model, messages: Vec<Message>) -> Value {
    let context = Context {
        messages,
        ..Context::default()
    };
    build_openai_body(model, &context, &StreamOptions::default())
}

fn messages(model: &Model, messages: Vec<Message>) -> Vec<Value> {
    body(model, messages)["messages"]
        .as_array()
        .unwrap()
        .clone()
}

fn with_options(model: &Model, options: StreamOptions) -> Value {
    let context = Context {
        tools: vec![tool()],
        ..Context::default()
    };
    build_openai_body(model, &context, &options)
}

#[test]
fn an_openai_host_streams_usage_stores_nothing_and_names_completion_tokens() {
    let got = body(&openai_model(), vec![]);
    assert_eq!(got["stream"], true);
    assert_eq!(got["stream_options"], json!({"include_usage": true}));
    assert_eq!(got["max_completion_tokens"], 100);
    assert_eq!(got["store"], false);
    assert!(got.get("max_tokens").is_none());
}

#[test]
fn a_loopback_writes_max_tokens_and_no_store_and_the_callers_limit_wins() {
    let got = body(&loopback_model(), vec![]);
    assert_eq!(got["max_tokens"], 100);
    assert!(got.get("store").is_none());
    let options = StreamOptions {
        max_tokens: Some(7),
        ..StreamOptions::default()
    };
    assert_eq!(with_options(&loopback_model(), options)["max_tokens"], 7);
    let quiet = with_compat(
        openai_model(),
        CompatOptions {
            supports_usage_in_streaming: Some(false),
            ..CompatOptions::default()
        },
    );
    assert!(body(&quiet, vec![]).get("stream_options").is_none());
}

#[test]
fn kimi_takes_a_temperature_only_at_exactly_one() {
    let at = |model: &Model, t: f64| {
        let options = StreamOptions {
            temperature: Some(t),
            ..StreamOptions::default()
        };
        with_options(model, options).get("temperature").cloned()
    };
    assert_eq!(at(&loopback_model(), 0.2), Some(json!(0.2)));
    let kimi = Model {
        provider: "kimi".into(),
        ..loopback_model()
    };
    assert_eq!(at(&kimi, 0.2), None);
    assert_eq!(at(&kimi, 1.0), Some(json!(1.0)));
}

#[test]
fn reasoning_effort_needs_a_reasoning_model_and_a_merge_that_supports_it() {
    let effort = |model: Model, level: &str| {
        let options = StreamOptions {
            reasoning_effort: Some(level.into()),
            ..StreamOptions::default()
        };
        with_options(&model, options)
            .get("reasoning_effort")
            .cloned()
    };
    let reasoning = |model: Model| Model {
        reasoning: true,
        ..model
    };
    assert_eq!(
        effort(reasoning(openai_model()), "high"),
        Some(json!("high"))
    );
    assert_eq!(effort(openai_model(), "high"), None);
    assert_eq!(effort(reasoning(loopback_model()), "high"), None);
    for (level, sent) in [
        ("minimal", "low"),
        ("medium", "high"),
        ("max", "max"),
        ("ultra", "max"),
    ] {
        assert_eq!(
            effort(reasoning(deepseek_model()), level),
            Some(json!(sent)),
            "{level}"
        );
    }
    for (id, level, sent) in [
        ("deepseek/deepseek-v4.1-flash", "medium", "high"),
        ("Qwen/Qwen3.8-Max", "medium", "medium"),
        ("Qwen/Qwen3.8-Max", "none", "off"),
    ] {
        let command_code = Model {
            id: id.into(),
            provider: "command-code".into(),
            ..reasoning(loopback_model())
        };
        assert_eq!(effort(command_code, level), Some(json!(sent)), "{id}");
    }
}

#[test]
fn a_tool_carries_its_schema_and_strict_only_where_the_merge_asks() {
    let got = with_options(&openai_model(), StreamOptions::default());
    assert_eq!(
        got["tools"],
        json!([{"type": "function", "function": {
            "name": "read", "description": "read a file",
            "parameters": {"type": "object"}, "strict": true,
        }}])
    );
    let loopback = with_options(&loopback_model(), StreamOptions::default());
    assert!(loopback["tools"][0]["function"].get("strict").is_none());
    let empty = Context {
        tools: vec![Tool {
            parameters: Value::Null,
            ..tool()
        }],
        ..Context::default()
    };
    let got = build_openai_body(&loopback_model(), &empty, &StreamOptions::default());
    assert_eq!(got["tools"][0]["function"]["parameters"], json!({}));
}

#[test]
fn tool_choice_is_spelled_four_ways_and_only_beside_tools() {
    let choose = |choice: ToolChoice| {
        let options = StreamOptions {
            tool_choice: Some(choice),
            ..StreamOptions::default()
        };
        with_options(&openai_model(), options)["tool_choice"].clone()
    };
    assert_eq!(choose(ToolChoice::Auto), "auto");
    assert_eq!(choose(ToolChoice::None), "none");
    assert_eq!(choose(ToolChoice::Required), "required");
    assert_eq!(
        choose(ToolChoice::Function("read".into())),
        json!({"type": "function", "function": {"name": "read"}})
    );
    let no_tools = StreamOptions {
        tool_choice: Some(ToolChoice::Auto),
        ..StreamOptions::default()
    };
    let got = build_openai_body(&openai_model(), &Context::default(), &no_tools);
    assert!(got.get("tool_choice").is_none());
}

#[test]
fn the_system_prompt_is_a_developer_role_only_for_a_reasoning_model_on_a_merge_that_has_it() {
    let role = |model: Model| {
        let context = Context {
            system_prompt: Some("be terse".into()),
            ..Context::default()
        };
        build_openai_body(&model, &context, &StreamOptions::default())["messages"][0]["role"]
            .clone()
    };
    assert_eq!(role(openai_model()), "system");
    let reasoning_openai = Model {
        reasoning: true,
        ..openai_model()
    };
    assert_eq!(role(reasoning_openai), "developer");
    let reasoning_loopback = Model {
        reasoning: true,
        ..loopback_model()
    };
    assert_eq!(role(reasoning_loopback), "system");
}

#[test]
fn user_text_is_a_string_and_parts_join_unless_an_image_makes_an_array() {
    assert_eq!(
        messages(&loopback_model(), vec![user("hello")])[0]["content"],
        "hello"
    );
    let joined = Message::User(UserContent::Parts(vec![text("one"), text("two")]));
    assert_eq!(
        messages(&loopback_model(), vec![joined])[0]["content"],
        "one\ntwo"
    );
    let pictured = Message::User(UserContent::Parts(vec![text("look"), image()]));
    assert_eq!(
        messages(&loopback_model(), vec![pictured])[0]["content"],
        json!([
            {"type": "text", "text": "look"},
            {"type": "image_url", "image_url": {"url": "data:image/png;base64,aGk="}},
        ])
    );
}

#[test]
fn only_the_last_user_message_carries_cache_control_under_openrouter_anthropic() {
    let openrouter = Model {
        id: "anthropic/claude".into(),
        provider: "openrouter".into(),
        base_url: Some("https://openrouter.ai/api".into()),
        ..loopback_model()
    };
    let got = messages(&openrouter, vec![user("first"), user("second")]);
    assert_eq!(got[0]["content"], "first");
    assert_eq!(
        got[1]["content"],
        json!([{"type": "text", "text": "second", "cache_control": {"type": "ephemeral"}}])
    );
    let other = Model {
        id: "openai/gpt".into(),
        ..openrouter
    };
    assert_eq!(
        messages(&other, vec![user("first"), user("second")])[1]["content"],
        "second"
    );
}
