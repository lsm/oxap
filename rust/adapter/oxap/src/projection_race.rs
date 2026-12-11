use oxap_adapter::runtime::Runtime;
use oxap_agent::Event;
use oxap_protocol::Envelope;
use oxap_provider::ToolCall;

use crate::RunEvents;

fn kinds(envelopes: &[Envelope]) -> Vec<String> {
    let kinds = envelopes
        .iter()
        .map(|envelope| envelope.envelope_type.to_string());
    kinds.collect()
}

#[test]
fn a_call_requested_after_its_run_began_cancelling_is_not_reopened() {
    let mut events = RunEvents::new(Runtime::default(), "s".into(), "r".into(), "m".into());
    events.started();
    let call = ToolCall {
        id: "call-1".into(),
        name: "Read".into(),
        arguments: "{}".into(),
        thought_signature: None,
    };
    let gated = events.project(Event::ToolCallGated(call.clone()));
    assert_eq!(
        kinds(&gated),
        ["action.call.requested", "action.call.started"]
    );
    let cancelling = events.cancelling();
    assert_eq!(
        kinds(&cancelling),
        ["run.status.updated", "action.call.cancelled"]
    );
    assert!(events.project(Event::ToolCallRequested(call)).is_empty());
}
