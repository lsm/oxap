use oxap_provider::{
    detect_provider_type, is_deepseek_model, is_openai_host, is_transparent_openai_proxy,
    merge_compat, CompatOptions, Model, ProviderType, ThinkingFormat, MAX_TOKENS_COMPLETION,
    MAX_TOKENS_PLAIN,
};

fn host_model(base_url: &str) -> Model {
    Model {
        provider: "openai".into(),
        base_url: Some(base_url.into()),
        compat: Some(CompatOptions::default()),
        ..Model::default()
    }
}

fn proxy(compat: CompatOptions) -> Model {
    Model {
        compat: Some(compat),
        ..host_model("http://proxy.test")
    }
}

#[test]
fn an_ollama_host_is_loopback_on_11434_and_nothing_else() {
    for url in [
        "http://127.0.0.1:11434",
        "http://127.0.0.1:11434/api/chat",
        "http://localhost:11434",
        "http://[::1]:11434",
        "http://LOCALHOST:11434",
    ] {
        assert_eq!(
            detect_provider_type(Some(url)),
            ProviderType::Ollama,
            "{url}"
        );
    }
    for url in [
        "http://127.0.0.1:11435",
        "http://localhost",
        "http://ollama.internal:11434",
        "http://example.com:11434/ollama",
        "http://127.0.0.2:11434",
        "http://[::1]11434",
        "not a url at all",
    ] {
        assert_ne!(
            detect_provider_type(Some(url)),
            ProviderType::Ollama,
            "{url}"
        );
    }
}

#[test]
fn an_openai_host_ends_in_openai_dot_com_on_a_label_boundary() {
    for url in [
        "https://api.openai.com/v1",
        "https://openai.com",
        "https://API.OPENAI.COM",
        "https://user:pass@api.openai.com/v1",
        "//api.openai.com/v1",
    ] {
        assert!(is_openai_host(Some(url)), "{url}");
        assert_eq!(detect_provider_type(Some(url)), ProviderType::OpenAiNative);
    }
    for url in [
        "https://notopenai.com",
        "https://api.openai.com.evil.example",
        "https://evil.example/?next=api.openai.com",
        "https://gateway.example/proxy/api.openai.com/v1/chat/completions",
        "https://api.openai.com:abc",
        "not a url at all",
    ] {
        assert!(!is_openai_host(Some(url)), "{url}");
    }
    assert!(!is_openai_host(None));
}

#[test]
fn detection_orders_its_chain_and_defaults_to_compatible() {
    let cases = [
        ("https://api.anthropic.com", ProviderType::Anthropic),
        (
            "https://api.githubcopilot.com",
            ProviderType::OpenAiCompatible,
        ),
        (
            "https://api.zukijourney.com",
            ProviderType::OpenAiCompatible,
        ),
        ("https://openrouter.ai/api", ProviderType::OpenAiCompatible),
        (
            "https://generativelanguage.googleapis.com/v1beta",
            ProviderType::Google,
        ),
        (
            "https://us-east1-aiplatform.googleapis.com",
            ProviderType::Google,
        ),
        (
            "https://a.b-aiplatform.googleapis.com",
            ProviderType::OpenAiCompatible,
        ),
        (
            "https://bedrock-runtime.us-east-1.amazonaws.com",
            ProviderType::Bedrock,
        ),
        ("https://foo.openai.azure.com", ProviderType::Azure),
        ("http://myollama.example", ProviderType::OpenAiCompatible),
        ("", ProviderType::Unknown),
    ];
    for (url, want) in cases {
        assert_eq!(detect_provider_type(Some(url)), want, "{url}");
    }
    assert_eq!(detect_provider_type(None), ProviderType::Unknown);
}

#[test]
fn an_openai_host_merges_to_the_native_values_and_a_spoof_does_not() {
    let openai = merge_compat(&host_model("https://proxy.openai.com"));
    assert!(openai.supports_developer_role && openai.supports_reasoning_effort);
    assert!(openai.supports_store && openai.supports_strict_mode);
    assert_eq!(openai.max_tokens_field, MAX_TOKENS_COMPLETION);

    for url in [
        "https://api.openai.com.evil.example",
        "http://127.0.0.1:8080/v1",
    ] {
        let merged = merge_compat(&host_model(url));
        assert!(!merged.supports_developer_role && !merged.supports_reasoning_effort);
        assert!(
            !merged.supports_store && !merged.supports_strict_mode,
            "{url}"
        );
        assert_eq!(merged.max_tokens_field, MAX_TOKENS_PLAIN);
        assert!(merged.supports_usage_in_streaming);
        assert_eq!(merged.thinking_format, ThinkingFormat::OpenAi);
    }
}

#[test]
fn compatible_hosts_refine_tool_ids_effort_and_thinking_format() {
    let mistral = merge_compat(&host_model("https://api.mistral.ai"));
    assert!(mistral.requires_mistral_tool_ids);
    let deepseek = merge_compat(&host_model("https://api.deepseek.com"));
    assert!(deepseek.supports_reasoning_effort && !deepseek.requires_thinking_as_text);
    let zai = merge_compat(&host_model("https://api.zukijourney.com"));
    assert_eq!(zai.thinking_format, ThinkingFormat::Zai);
    let qwen = merge_compat(&host_model("https://dashscope-intl.aliyuncs.com"));
    assert_eq!(qwen.thinking_format, ThinkingFormat::Qwen);
    assert!(!merge_compat(&host_model("https://api.groq.com")).requires_mistral_tool_ids);
}

#[test]
fn deepseek_and_command_code_take_an_effort_from_a_reasoning_model() {
    let gateway = Model {
        provider: "deepseek".into(),
        base_url: Some("https://gateway.corp/v1".into()),
        reasoning: true,
        ..Model::default()
    };
    assert!(is_deepseek_model(&gateway));
    assert!(merge_compat(&gateway).supports_reasoning_effort);
    assert!(
        !merge_compat(&Model {
            reasoning: false,
            ..gateway.clone()
        })
        .supports_reasoning_effort
    );
    let command_code = Model {
        provider: "command-code".into(),
        base_url: Some("https://api.openai.com".into()),
        ..Model::default()
    };
    assert!(!merge_compat(&command_code).supports_reasoning_effort);
    assert!(
        merge_compat(&Model {
            reasoning: true,
            ..command_code
        })
        .supports_reasoning_effort
    );
}

#[test]
fn a_proxy_is_transparent_only_with_all_three_flags_on_an_openai_model() {
    let full = proxy(CompatOptions {
        supports_store: Some(true),
        supports_developer_role: Some(true),
        supports_reasoning_effort: Some(true),
        ..CompatOptions::default()
    });
    assert!(is_transparent_openai_proxy(&full));
    let merged = merge_compat(&full);
    assert!(merged.supports_developer_role && merged.supports_strict_mode);
    assert_eq!(merged.max_tokens_field, MAX_TOKENS_PLAIN);

    let partial = proxy(CompatOptions {
        supports_store: Some(true),
        supports_developer_role: Some(true),
        ..CompatOptions::default()
    });
    assert!(!is_transparent_openai_proxy(&partial));
    assert!(!merge_compat(&partial).supports_strict_mode);
    assert!(!is_transparent_openai_proxy(&Model {
        provider: "azure".into(),
        ..full.clone()
    }));
    assert!(!is_transparent_openai_proxy(&Model {
        compat: None,
        ..full
    }));
}

#[test]
fn a_models_own_compat_wins_over_every_default() {
    let merged = merge_compat(&Model {
        compat: Some(CompatOptions {
            supports_store: Some(true),
            supports_developer_role: Some(true),
            supports_reasoning_effort: Some(false),
            supports_usage_in_streaming: Some(false),
            max_tokens_field: Some(MAX_TOKENS_COMPLETION.into()),
            requires_tool_result_name: Some(true),
            requires_assistant_after_tool_result: Some(true),
            requires_thinking_as_text: Some(true),
            requires_mistral_tool_ids: Some(true),
            thinking_format: Some(ThinkingFormat::Qwen),
            supports_strict_mode: Some(true),
            supports_anthropic_cache_ttl: None,
        }),
        ..host_model("http://127.0.0.1:8080/v1")
    });
    assert!(merged.supports_store && merged.supports_developer_role);
    assert!(!merged.supports_reasoning_effort && !merged.supports_usage_in_streaming);
    assert_eq!(merged.max_tokens_field, MAX_TOKENS_COMPLETION);
    assert!(merged.requires_tool_result_name && merged.requires_assistant_after_tool_result);
    assert!(merged.requires_thinking_as_text && merged.requires_mistral_tool_ids);
    assert_eq!(merged.thinking_format, ThinkingFormat::Qwen);
    assert!(merged.supports_strict_mode);
}
