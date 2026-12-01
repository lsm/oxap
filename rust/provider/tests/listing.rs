use oxap_provider::{parse_model_listing, DiscoveredModel, InvalidListing};

#[test]
fn parse_model_listing_reads_the_members_zig_reads() {
    let models = parse_model_listing(
        br#"{"data":[
            {"id":"a","display_name":"A","context_length":200000,"max_output_tokens":32000,"supports_reasoning":true,"supports_image_in":false},
            {"id":"b","context_length":null,"context_window":64000.9,"max_tokens":0,"reasoning":null,"effort":{"supported_levels":["low"]},"input_modalities":["text","IMAGE"]},
            {"id":"c","modalities":["text"],"context_length":5000000000,"context_window":100},
            {"id":""},
            {"name":"no id"},
            "not an object"
        ]}"#,
    )
    .unwrap();
    assert_eq!(
        models,
        vec![
            DiscoveredModel {
                id: "a".into(),
                name: "A".into(),
                context_window: 200000,
                max_tokens: 32000,
                reasoning: Some(true),
                image_input: Some(false),
                chat_endpoint: false,
            },
            DiscoveredModel {
                id: "b".into(),
                context_window: 64000,
                reasoning: Some(true),
                image_input: Some(true),
                ..DiscoveredModel::default()
            },
            DiscoveredModel {
                id: "c".into(),
                context_window: 100,
                image_input: Some(false),
                ..DiscoveredModel::default()
            },
        ]
    );
}

#[test]
fn parse_model_listing_refuses_a_body_without_a_data_array() {
    for body in [
        "[]",
        "null",
        "{}",
        r#"{"data":null}"#,
        r#"{"data":{}}"#,
        "not json",
    ] {
        assert_eq!(
            parse_model_listing(body.as_bytes()),
            Err(InvalidListing),
            "{body}"
        );
    }
}

#[test]
fn only_a_listing_naming_the_chat_completions_endpoint_marks_it() {
    let models = parse_model_listing(
        br#"{"data":[
            {"id":"chat","supported_endpoints":["/messages","/chat/completions"]},
            {"id":"responses","supported_endpoints":["/responses"]},
            {"id":"mixed","supported_endpoints":["/chat/completions",1]},
            {"id":"absent"}
        ]}"#,
    )
    .unwrap();
    let marked: Vec<_> = models
        .iter()
        .map(|model| (model.id.as_str(), model.chat_endpoint))
        .collect();
    assert_eq!(
        marked,
        [
            ("chat", true),
            ("responses", false),
            ("mixed", false),
            ("absent", false)
        ]
    );
}
