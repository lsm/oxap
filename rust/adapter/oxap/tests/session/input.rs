use oxap_protocol::{InputAnswer, UserInputResolveRequest};

use super::*;

const QUESTIONS: &str = r#"{"title":"Deploy","questions":[{"id":"env","prompt":"Where?","kind":"single_choice","options":[{"id":"prod","label":"Production"},{"id":"dev","label":"Development"}]},{"id":"note","prompt":"Why?","kind":"text","required":false}]}"#;

fn asks(arguments: &str) -> Turn {
    calls_to("request_user_input", arguments)
}

fn reply(requested: &Envelope, answers: Vec<InputAnswer>) -> InteractionResolution {
    let asked = payload(requested);
    let text = |field: &str| asked[field].as_str().unwrap().to_owned();
    InteractionResolution {
        run_id: text("run_id").into(),
        responded_by: text("responded_by").into(),
        permission: None,
        input: Some(UserInputResolveRequest {
            interaction_id: text("interaction_id").into(),
            requested_by: text("requested_by").into(),
            responded_by: text("responded_by").into(),
            session_id: text("session_id").into(),
            run_id: text("run_id").into(),
            answers,
        }),
    }
}

fn chose(question: &str, options: &[&str]) -> InputAnswer {
    InputAnswer {
        question_id: question.into(),
        selected_option_ids: options.iter().map(|id| (*id).into()).collect(),
        ..InputAnswer::default()
    }
}

#[test]
fn a_question_the_model_asks_waits_for_the_responder_and_the_answer_reaches_the_model() {
    let (config, heard) = recorded(vec![asks(QUESTIONS), answers("deploying")]);
    let adapter = adapter(config);
    let session = open(&adapter);
    let (admission, mut stream) = submit(session.as_ref(), prompt("ship"), "submit-1").unwrap();
    let mut events = until(&mut stream, "user.input.requested");
    let requested = events.last().unwrap().clone();
    let asked = payload(&requested);
    assert_eq!(asked["requested_by"], "oxap.agent");
    assert_eq!(asked["responded_by"], "client");
    assert_eq!(asked["title"], "Deploy");
    assert_eq!(asked["questions"][0]["required"], true);
    assert_eq!(asked["questions"][1].get("required"), None);
    let state = block_on(session.state()).unwrap();
    assert_eq!(state.status, SessionStatus::WAITING_FOR_INPUT);
    let pending = state.active_runs[0].pending_interactions[0].as_str();
    assert_eq!(asked["interaction_id"], pending);

    for wrong in [
        vec![chose("note", &[])],
        vec![chose("env", &["staging"])],
        vec![chose("env", &["prod"]), chose("env", &["dev"])],
        vec![chose("env", &["prod"]), chose("elsewhere", &["prod"])],
    ] {
        let refused = block_on(session.resolve(reply(&requested, wrong)));
        assert_eq!(refused, Err(Error::InvalidResolution));
    }
    let mut stranger = reply(&requested, vec![chose("env", &["prod"])]);
    stranger.input.as_mut().unwrap().responded_by = "stranger".into();
    let refused = block_on(session.resolve(stranger));
    assert_eq!(refused, Err(Error::WrongResponder));

    let good = reply(&requested, vec![chose("env", &["prod"])]);
    assert_eq!(block_on(session.resolve(good.clone())), Ok(()));
    assert_eq!(
        block_on(session.resolve(good)),
        Err(Error::InteractionNotFound)
    );
    let asked_at = events.len();
    events.extend(drain(&mut stream, WAIT));
    assert_eq!(
        kinds(&events)[asked_at..asked_at + 4],
        [
            "run.status.updated",
            "user.input.resolved",
            "run.status.updated",
            "action.call.completed"
        ]
    );
    let resolved = payload(&events[asked_at + 1]);
    assert_eq!(resolved["status"], "submitted");
    assert_eq!(
        resolved["answers"],
        json!([{"question_id": "env", "selected_option_ids": ["prod"]}])
    );
    valid(&adapter, admission, events);
    assert_eq!(
        said(&heard.try_iter().last().unwrap()).last().unwrap(),
        r#"tool: [{"question_id":"env","selected_option_ids":["prod"]}]"#
    );
}

#[test]
fn a_question_the_model_asks_badly_fails_its_call_and_asks_nobody() {
    for asked in [
        r#"{"questions":[]}"#,
        r#"{"questions":[{"id":"a","prompt":"","kind":"text"}]}"#,
        r#"{"questions":[{"id":"a","prompt":"Why?","kind":"text","options":[{"id":"x","label":"X"}]}]}"#,
        r#"{"questions":[{"id":"a","prompt":"Which?","kind":"single_choice","options":[{"id":"x","label":""}]}]}"#,
    ] {
        let (config, heard) = recorded(vec![asks(asked), answers("ok")]);
        let adapter = adapter(config);
        let events = run(&adapter, open(&adapter).as_ref(), "ship", "submit-1");
        assert!(!kinds(&events).contains(&"user.input.requested"), "{asked}");
        assert!(kinds(&events).contains(&"action.call.failed"), "{asked}");
        let told = said(&heard.try_iter().last().unwrap());
        assert!(told.last().unwrap().starts_with("tool: "));
        assert_ne!(told.last().unwrap(), "tool: request_user_input ran");
    }
}

#[test]
fn cancelling_a_run_that_waits_on_a_question_closes_the_question() {
    let (config, _heard) = recorded(vec![asks(QUESTIONS)]);
    let adapter = adapter(config);
    let session = open(&adapter);
    let (admission, mut stream) = submit(session.as_ref(), prompt("ship"), "submit-1").unwrap();
    let mut events = until(&mut stream, "user.input.requested");
    let requested = events.last().unwrap().clone();
    let status = cancel(session.as_ref(), admission.run_id.as_ref());
    assert_eq!(status, Ok(RunStatus::CANCELLING));
    events.extend(drain(&mut stream, WAIT));
    let resolved = events
        .iter()
        .find(|event| event.envelope_type.as_str() == "user.input.resolved")
        .expect("the question is closed");
    assert_eq!(payload(resolved)["status"], "cancelled");
    assert_eq!(kinds(&events).last(), Some(&"run.cancelled"));
    let late = reply(&requested, vec![chose("env", &["prod"])]);
    let refused = block_on(session.resolve(late));
    assert_eq!(refused, Err(Error::InteractionNotFound));
    valid(&adapter, admission, events);
}

#[test]
fn an_open_that_declines_user_input_is_not_offered_the_question_tool() {
    let tools = |metadata: Value| {
        let (config, _heard) = recorded(Vec::new());
        let adapter = adapter(config);
        let opening = OpenRequest {
            metadata: serde_json::from_value(json!({"oxap": metadata})).unwrap(),
            ..opening()
        };
        let session = block_on(adapter.open(opening)).unwrap();
        let listed = block_on(session.tool_lister().unwrap().tools(Default::default()));
        let names = listed
            .unwrap()
            .tools
            .tools
            .into_iter()
            .map(|tool| tool.name);
        names.collect::<Vec<_>>()
    };
    assert!(tools(json!({})).contains(&"request_user_input".to_owned()));
    let declined = tools(json!({"user_input": false}));
    assert!(!declined.contains(&"request_user_input".to_owned()));
    let descriptor = block_on(adapter(config(Vec::new())).probe()).unwrap();
    let features = descriptor.capabilities.features;
    assert_eq!(features["user_input"].level, "native");
}

#[test]
fn a_host_tool_named_request_user_input_is_the_one_offered_and_called() {
    let (mut config, heard) = recorded(vec![asks(QUESTIONS), answers("ok")]);
    config.tools = vec![oxap_provider::Tool {
        name: "request_user_input".into(),
        description: "the host's own".into(),
        parameters: json!({"type": "object"}),
    }];
    let adapter = adapter(config);
    let session = open(&adapter);
    let listed = block_on(session.tool_lister().unwrap().tools(Default::default()));
    let tools = listed.unwrap().tools.tools;
    let described: Vec<_> = tools.iter().map(|tool| tool.description.as_str()).collect();
    assert_eq!(described, ["the host's own"]);
    let events = run(&adapter, session.as_ref(), "ship", "submit-1");
    assert!(!kinds(&events).contains(&"user.input.requested"));
    let told = said(&heard.try_iter().last().unwrap());
    assert_eq!(told.last().unwrap(), "tool: request_user_input ran");

    let (mut config, _heard) = recorded(vec![asks(QUESTIONS)]);
    config.tools = vec![oxap_provider::Tool {
        name: "request_user_input".into(),
        description: "the host's own".into(),
        parameters: json!({"type": "object"}),
    }];
    let asking = super::adapter(config).with_permission_mode(PermissionMode::Ask);
    let session = open(&asking);
    let (_, mut stream) = submit(session.as_ref(), prompt("ship"), "submit-2").unwrap();
    until(&mut stream, "action.permission.requested");
}
