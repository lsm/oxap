use oxap_provider::Tool;
use serde_json::value::to_raw_value;

use super::*;

struct Offered {
    script: Arc<dyn Streamer>,
    offered: Sender<Vec<String>>,
}

impl Streamer for Offered {
    fn stream(&self, request: TurnRequest, done: Receiver<()>) -> Receiver<Event> {
        let names = request.tools.iter().map(|tool| tool.name.clone());
        self.offered.send(names.collect()).unwrap();
        self.script.stream(request, done)
    }
}

fn offering(turns: Vec<Turn>) -> (Adapter, Receiver<Vec<String>>) {
    let (offered, heard) = unbounded();
    let mut config = config(turns);
    config.tools = ["Read", "Write"]
        .map(|name| Tool {
            name: name.into(),
            description: name.into(),
            parameters: json!({"type": "object"}),
        })
        .into();
    config.streamer = Arc::new(Offered {
        script: config.streamer,
        offered,
    });
    (adapter(config), heard)
}

fn choosing(text: &str, choice: Value) -> MessageSubmitRequest {
    MessageSubmitRequest {
        tool_choice: Some(to_raw_value(&choice).unwrap()),
        ..prompt(text)
    }
}

#[test]
fn a_run_is_offered_only_the_tools_it_chose_and_the_next_run_all_of_them() {
    let turns = vec![answers("one"), answers("two"), answers("three")];
    let (adapter, offered) = offering(turns);
    let session = open(&adapter);
    let only_read = choosing("hi", json!({"allowed": ["Read"]}));
    let (admission, mut stream) = submit(session.as_ref(), only_read.clone(), "submit-1").unwrap();
    valid_as(&adapter, only_read, admission, drain(&mut stream, WAIT));
    assert_eq!(offered.recv_timeout(WAIT).unwrap(), ["Read"]);
    let no_write = choosing("again", json!({"disallowed": ["Write"]}));
    let (_, mut stream) = submit(session.as_ref(), no_write, "submit-2").unwrap();
    drain(&mut stream, WAIT);
    let asks = "request_user_input";
    assert_eq!(offered.recv_timeout(WAIT).unwrap(), ["Read", asks]);
    run(&adapter, session.as_ref(), "all", "submit-3");
    assert_eq!(offered.recv_timeout(WAIT).unwrap(), ["Read", "Write", asks]);
}

#[test]
fn a_call_to_a_tool_the_run_left_out_fails_as_refused_by_policy_without_running() {
    let turns = vec![calls_to("Write", "{}"), answers("done")];
    let (adapter, offered) = offering(turns);
    let session = open(&adapter);
    let only_read = choosing("hi", json!({"allowed": ["Read"]}));
    let (admission, mut stream) = submit(session.as_ref(), only_read.clone(), "submit-1").unwrap();
    let events = drain(&mut stream, WAIT);
    valid_as(&adapter, only_read, admission, events.clone());
    let failed = events
        .iter()
        .find(|event| event.envelope_type.as_str() == "action.call.failed")
        .expect("the left-out call fails");
    assert_eq!(payload(failed)["error"]["code"], "refused_by_policy");
    let ran = events
        .iter()
        .any(|event| event.envelope_type.as_str() == "action.call.completed");
    assert!(!ran, "a left-out tool ran");
    assert_eq!(offered.recv_timeout(WAIT).unwrap(), ["Read"]);
}

#[test]
fn a_name_outside_an_unpublished_catalog_is_admitted_and_offers_nothing_more() {
    let (adapter, offered) = offering(vec![answers("one")]);
    let session = open(&adapter);
    let outside = choosing("hi", json!({"allowed": ["Read", "Nope"]}));
    let (admission, mut stream) = submit(session.as_ref(), outside.clone(), "submit-1").unwrap();
    valid_as(&adapter, outside, admission, drain(&mut stream, WAIT));
    assert_eq!(offered.recv_timeout(WAIT).unwrap(), ["Read"]);
}

#[test]
fn a_choice_that_is_not_the_typed_policy_is_refused_before_the_run() {
    let (adapter, _) = offering(Vec::new());
    let session = open(&adapter);
    let refusal = |choice| {
        let request = choosing("hi", choice);
        match submit(session.as_ref(), request, "submit-1").err().unwrap() {
            Error::UnsupportedControl(control) => *control,
            other => panic!("{other}, want an unsupported control"),
        }
    };
    let both = refusal(json!({"allowed": [], "disallowed": []}));
    assert_eq!(both.feature, "run.tool_selection");
    assert_eq!(
        both.detail,
        "tool_choice allowed and disallowed are mutually exclusive"
    );
    assert_eq!(block_on(session.state()).unwrap().active_runs.len(), 0);
}
