use oxap_provider::{
    build_anthropic_body, is_anthropic_host, AnthropicOptions, CacheRetention, CompatOptions,
    ContentPart, Context, ImagePart, Message, Model, TextPart, Tool, ToolChoice, UserContent,
    OAUTH_SYSTEM_TEXT,
};
use serde_json::{json, Value};

fn claude() -> Model {
    Model {
        id: "claude-sonnet-4-5".into(),
        api: "anthropic-messages".into(),
        provider: "anthropic".into(),
        base_url: Some("https://api.anthropic.com".into()),
        compat: Some(CompatOptions::default()),
        max_tokens: 30000,
        ..Model::default()
    }
}

fn reasoning(model: Model) -> Model {
    Model {
        reasoning: true,
        ..model
    }
}

fn deepseek() -> Model {
    Model {
        id: "deepseek-reasoner".into(),
        provider: "deepseek".into(),
        base_url: Some("https://api.deepseek.com/anthropic".into()),
        ..reasoning(claude())
    }
}

fn body(model: &Model, context: &Context, options: &AnthropicOptions) -> Value {
    build_anthropic_body(model, context, options, "").0
}

fn with_options(model: &Model, options: AnthropicOptions) -> Value {
    body(model, &Context::default(), &options)
}

fn prompted(prompt: &str) -> Context {
    Context {
        system_prompt: Some(prompt.into()),
        ..Context::default()
    }
}

fn text(t: &str) -> ContentPart {
    ContentPart::Text(TextPart { text: t.into() })
}

fn thinking(level: &str, effort: &str) -> AnthropicOptions {
    AnthropicOptions {
        thinking_enabled: true,
        thinking_level: level.into(),
        thinking_effort: effort.into(),
        ..AnthropicOptions::default()
    }
}

#[test]
fn the_anthropic_host_test_is_exact_and_ignores_case() {
    assert!(is_anthropic_host(Some("https://api.anthropic.com")));
    assert!(is_anthropic_host(Some("https://API.Anthropic.com/v1")));
    assert!(!is_anthropic_host(Some("https://eu.anthropic.com")));
    assert!(!is_anthropic_host(Some("api.anthropic.com")));
    assert!(!is_anthropic_host(None));
}

#[test]
fn max_tokens_is_a_third_of_the_model_capped_at_32000_and_the_callers_limit_wins() {
    let body = with_options(&claude(), AnthropicOptions::default());
    assert_eq!(body["model"], "claude-sonnet-4-5");
    assert_eq!(body["max_tokens"], 10000);
    assert_eq!(body["stream"], true);
    assert!(body.get("stream_options").is_none());
    let huge = Model {
        max_tokens: 300000,
        ..claude()
    };
    assert_eq!(
        with_options(&huge, AnthropicOptions::default())["max_tokens"],
        32000
    );
    let own = AnthropicOptions {
        max_tokens: Some(7),
        ..AnthropicOptions::default()
    };
    assert_eq!(with_options(&claude(), own)["max_tokens"], 7);
}

#[test]
fn the_system_prompt_is_a_cached_text_block_and_an_empty_one_is_absent() {
    let body = body(
        &claude(),
        &prompted("be terse"),
        &AnthropicOptions::default(),
    );
    assert_eq!(
        body["system"],
        json!([{"type": "text", "text": "be terse", "cache_control": {"type": "ephemeral"}}])
    );
    let empty = build_anthropic_body(&claude(), &prompted(""), &AnthropicOptions::default(), "").0;
    assert!(empty.get("system").is_none());
}

#[test]
fn an_oauth_key_prefixes_the_claude_code_sentence_and_writes_it_without_a_prompt() {
    let options = AnthropicOptions::default();
    let (plain, is_oauth) =
        build_anthropic_body(&claude(), &prompted("be terse"), &options, "sk-ant-x");
    assert!(!is_oauth);
    assert_eq!(plain["system"][0]["text"], "be terse");
    let (oauth, is_oauth) =
        build_anthropic_body(&claude(), &prompted("be terse"), &options, "sk-ant-oat01-x");
    assert!(is_oauth);
    assert_eq!(
        oauth["system"][0]["text"],
        format!("{OAUTH_SYSTEM_TEXT}\n\nbe terse")
    );
    let (bare, _) = build_anthropic_body(&claude(), &prompted(""), &options, "sk-ant-oat01-x");
    assert_eq!(bare["system"][0]["text"], OAUTH_SYSTEM_TEXT);
}

#[test]
fn a_long_ttl_needs_a_long_retention_and_the_anthropic_host_or_the_compat_flag() {
    let ttl = |model: &Model, retention: Option<CacheRetention>| {
        let options = AnthropicOptions {
            cache_retention: retention,
            ..AnthropicOptions::default()
        };
        body(model, &prompted("s"), &options)["system"][0]
            .get("cache_control")
            .cloned()
    };
    let gateway = Model {
        base_url: Some("https://gateway.test".into()),
        ..claude()
    };
    let flagged = Model {
        compat: Some(CompatOptions {
            supports_anthropic_cache_ttl: Some(true),
            ..CompatOptions::default()
        }),
        ..gateway.clone()
    };
    let long = Some(CacheRetention::Long);
    let hour = Some(json!({"type": "ephemeral", "ttl": "1h"}));
    let plain = Some(json!({"type": "ephemeral"}));
    assert_eq!(ttl(&claude(), long), hour);
    assert_eq!(ttl(&flagged, long), hour);
    assert_eq!(ttl(&gateway, long), plain);
    assert_eq!(ttl(&claude(), Some(CacheRetention::Short)), plain);
    assert_eq!(ttl(&claude(), None), plain);
    assert_eq!(ttl(&claude(), Some(CacheRetention::None)), None);
}

#[test]
fn temperature_is_dropped_only_when_thinking_is_emitted_at_a_value_other_than_one() {
    let at = |temperature: f64, thinking_enabled: bool| AnthropicOptions {
        temperature: Some(temperature),
        thinking_enabled,
        ..AnthropicOptions::default()
    };
    let model = reasoning(claude());
    assert!(with_options(&model, at(0.3, true))
        .get("temperature")
        .is_none());
    assert_eq!(with_options(&model, at(1.0, true))["temperature"], 1.0);
    assert_eq!(with_options(&model, at(0.3, false))["temperature"], 0.3);
    assert_eq!(with_options(&claude(), at(0.3, true))["temperature"], 0.3);
}

#[test]
fn a_tool_carries_its_schema_under_input_schema_and_tool_choice_needs_no_tools() {
    let context = Context {
        tools: vec![Tool {
            name: "Read".into(),
            description: "read a file".into(),
            parameters: Value::Null,
        }],
        ..Context::default()
    };
    let body = body(&claude(), &context, &AnthropicOptions::default());
    assert_eq!(
        body["tools"],
        json!([{"name": "Read", "description": "read a file", "input_schema": {}}])
    );
    let choice = |choice: ToolChoice| {
        let options = AnthropicOptions {
            tool_choice: Some(choice),
            ..AnthropicOptions::default()
        };
        with_options(&claude(), options)["tool_choice"].clone()
    };
    assert_eq!(choice(ToolChoice::Auto), json!({"type": "auto"}));
    assert_eq!(choice(ToolChoice::None), json!({"type": "none"}));
    assert_eq!(choice(ToolChoice::Required), json!({"type": "any"}));
    assert_eq!(
        choice(ToolChoice::Function("Read".into())),
        json!({"type": "tool", "name": "Read"})
    );
}

#[test]
fn a_user_id_is_written_under_metadata() {
    let options = AnthropicOptions {
        user_id: Some("u-1".into()),
        ..AnthropicOptions::default()
    };
    assert_eq!(
        with_options(&claude(), options)["metadata"],
        json!({"user_id": "u-1"})
    );
}

#[test]
fn only_the_last_user_message_carries_cache_control_and_parts_stay_an_array() {
    let image = ContentPart::Image(ImagePart {
        data: "aGk=".into(),
        media_type: "image/png".into(),
    });
    let context = Context {
        messages: vec![
            Message::User(UserContent::Text("first".into())),
            Message::User(UserContent::Parts(vec![text("only")])),
            Message::User(UserContent::Parts(vec![image, text("one"), text("two")])),
        ],
        ..Context::default()
    };
    let messages = body(&claude(), &context, &AnthropicOptions::default())["messages"].clone();
    assert_eq!(
        messages,
        json!([
            {"role": "user", "content": "first"},
            {"role": "user", "content": [{"type": "text", "text": "only"}]},
            {"role": "user", "content": [
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "aGk="}},
                {"type": "text", "text": "one"},
                {"type": "text", "text": "two", "cache_control": {"type": "ephemeral"}},
            ]},
        ])
    );
    let last_text = Context {
        messages: vec![Message::User(UserContent::Text("hi".into()))],
        ..Context::default()
    };
    assert_eq!(
        body(&claude(), &last_text, &AnthropicOptions::default())["messages"][0]["content"],
        json!([{"type": "text", "text": "hi", "cache_control": {"type": "ephemeral"}}])
    );
    let uncached = AnthropicOptions {
        cache_retention: Some(CacheRetention::None),
        ..AnthropicOptions::default()
    };
    assert_eq!(
        body(&claude(), &last_text, &uncached)["messages"][0]["content"],
        "hi"
    );
}

#[test]
fn an_adaptive_model_declares_adaptive_thinking_with_its_effort() {
    for id in ["claude-opus-4-6", "claude-opus-4.6"] {
        let model = Model {
            id: id.into(),
            ..reasoning(claude())
        };
        let body = with_options(&model, thinking("", "high"));
        assert_eq!(body["thinking"], json!({"type": "adaptive"}));
        assert_eq!(body["output_config"], json!({"effort": "high"}));
    }
}

#[test]
fn the_budget_is_guarded_defaulted_and_clamped() {
    let budget = |max: u32, tokens: Option<u32>| {
        let options = AnthropicOptions {
            max_tokens: Some(max),
            thinking_budget_tokens: tokens,
            ..thinking("", "")
        };
        with_options(&reasoning(claude()), options)
            .get("thinking")
            .cloned()
    };
    assert_eq!(budget(1000, Some(2048)), None);
    let enabled = |tokens: u32| Some(json!({"type": "enabled", "budget_tokens": tokens}));
    assert_eq!(budget(8000, Some(2048)), enabled(2048));
    assert_eq!(budget(8000, None), enabled(1024));
    assert_eq!(budget(8000, Some(10)), enabled(1024));
    assert_eq!(budget(1200, Some(4096)), enabled(1199));
    assert_eq!(
        with_options(&claude(), thinking("", "")).get("thinking"),
        None
    );
}

#[test]
fn deepseek_is_sent_enabled_with_the_documented_effort_below_the_claude_limit() {
    for (level, effort) in [
        ("minimal", "low"),
        ("low", "low"),
        ("medium", "high"),
        ("xhigh", "high"),
        ("ultra", "max"),
    ] {
        let options = AnthropicOptions {
            max_tokens: Some(512),
            ..thinking(level, "max")
        };
        let body = with_options(&deepseek(), options);
        assert_eq!(body["thinking"], json!({"type": "enabled"}));
        assert_eq!(body["output_config"], json!({"effort": effort}), "{level}");
        assert_eq!(body["max_tokens"], 512);
    }
    for effort in ["low", "high", "max"] {
        let body = with_options(&deepseek(), thinking("", effort));
        assert_eq!(body["output_config"], json!({"effort": effort}));
    }
    let undocumented = with_options(&deepseek(), thinking("", "medium"));
    assert_eq!(undocumented["thinking"], json!({"type": "enabled"}));
    assert!(undocumented.get("output_config").is_none());
}

#[test]
fn the_deepseek_branch_follows_the_provider_label_and_not_the_host() {
    let proxied = Model {
        base_url: Some("https://gateway.internal/v1".into()),
        ..deepseek()
    };
    assert_eq!(
        with_options(&proxied, thinking("high", ""))["thinking"],
        json!({"type": "enabled"})
    );
    let relabelled = Model {
        provider: "openai".into(),
        ..deepseek()
    };
    assert_eq!(
        with_options(&relabelled, thinking("high", ""))["thinking"],
        json!({"type": "enabled", "budget_tokens": 1024})
    );
}
