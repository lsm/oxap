use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use futures::executor::block_on;
use oxap_adapter::memory::{Config, Memory};
use oxap_adapter::OpenRequest;
use oxap_binding::{MemoryRuns, MemoryStore, OpenRun, RunAction, RunRecord, Runs};
use oxap_protocol::{
    Message, MessageContent, MessageRole, MessageSubmitRequest, RequestedDeliveryMode, RunId,
    SessionId,
};
use oxap_serve::{Hub, HubError, HubOptions, Registry};

struct UnsettlingRuns {
    runs: MemoryRuns,
    failing: AtomicBool,
}

impl Runs for UnsettlingRuns {
    fn append_run(&self, record: RunRecord) -> Result<(), oxap_binding::Error> {
        if self.failing.load(Ordering::SeqCst) && record.action == RunAction::Settled {
            return Err(std::io::Error::other("the run file is read-only").into());
        }
        self.runs.append_run(record)
    }

    fn open_runs(&self, session_id: &str) -> Result<Vec<OpenRun>, oxap_binding::Error> {
        self.runs.open_runs(session_id)
    }
}

fn hub_over(runs: Arc<dyn Runs>) -> Hub {
    let mut registry = Registry::new();
    registry
        .register("memory", Arc::new(Memory::new(Config::default())))
        .unwrap();
    Hub::with_options(
        registry,
        HubOptions {
            bindings: Some(Arc::new(MemoryStore::default())),
            runs: Some(runs),
            ..HubOptions::default()
        },
    )
}

fn kept_prompts(hub: &Hub, runs: &dyn Runs, id: &str, records: &[(&str, &str)]) {
    let opened = block_on(hub.open(
        "memory",
        OpenRequest {
            session_id: id.into(),
            ..OpenRequest::default()
        },
    ))
    .unwrap();
    block_on(opened.session.close()).unwrap();
    let prompt = serde_json::to_string(&MessageSubmitRequest {
        session_id: id.into(),
        delivery: RequestedDeliveryMode::QUEUE,
        messages: vec![Message {
            role: MessageRole::USER,
            content: MessageContent::from_text("kept"),
            ..Message::default()
        }],
        ..MessageSubmitRequest::default()
    })
    .unwrap();
    for (run_id, replaces) in records {
        runs.append_run(RunRecord {
            action: RunAction::Admitted,
            session_id: id.into(),
            run_id: (*run_id).into(),
            request: prompt.clone(),
            replaces: (*replaces).into(),
            ..RunRecord::default()
        })
        .unwrap();
    }
}

fn reopen_withdrawing(hub: &Hub, id: &str, named: &[&str]) -> Result<oxap_serve::Opened, HubError> {
    block_on(hub.open(
        "memory",
        OpenRequest {
            session_id: SessionId::from(id),
            reopen: true,
            withdraw_held: named.iter().map(|run| RunId::from(*run)).collect(),
            ..OpenRequest::default()
        },
    ))
}

fn open_ids(runs: &dyn Runs, id: &str) -> Vec<String> {
    runs.open_runs(id)
        .unwrap()
        .into_iter()
        .map(|run| run.run_id)
        .collect()
}

#[test]
fn a_reopen_withdraws_a_held_prompt_by_its_current_or_root_id_and_sends_the_rest() {
    let runs = Arc::new(MemoryRuns::default());
    let hub = hub_over(runs.clone());
    kept_prompts(
        &hub,
        runs.as_ref(),
        "session-withdraw",
        &[
            ("run-first", ""),
            ("run-sent", ""),
            ("run-root", ""),
            ("run-chained", "run-root"),
        ],
    );

    let state = reopen_withdrawing(&hub, "session-withdraw", &["run-first", "run-root"])
        .unwrap()
        .state;
    let got = state.recovery.unwrap().redelivered_runs;
    assert_eq!(got.len(), 3, "{got:?}");
    assert!(got[0].withdrawn && got[0].run_id.is_none(), "{:?}", got[0]);
    assert_eq!(got[0].previous_run_id.as_str(), "run-first");
    assert_eq!(got[0].root_run_id.as_str(), "run-first");
    assert!(!got[1].withdrawn && got[1].run_id.is_some(), "{:?}", got[1]);
    assert_eq!(got[1].previous_run_id.as_str(), "run-sent");
    assert!(got[2].withdrawn && got[2].run_id.is_none(), "{:?}", got[2]);
    assert_eq!(got[2].previous_run_id.as_str(), "run-chained");
    assert_eq!(got[2].root_run_id.as_str(), "run-root");
    assert_eq!(state.active_runs.len(), 1, "{:?}", state.active_runs);
    assert_eq!(Some(&state.active_runs[0].run_id), got[1].run_id.as_ref());
    assert_eq!(state.active_runs[0].queue_position, Some(1));
    let open = open_ids(runs.as_ref(), "session-withdraw");
    assert!(
        !open
            .iter()
            .any(|run| run == "run-first" || run == "run-chained"),
        "{open:?}"
    );
}

#[test]
fn a_withdrawal_the_run_file_cannot_record_is_not_reported_withdrawn_and_is_not_sent() {
    let store = Arc::new(UnsettlingRuns {
        runs: MemoryRuns::default(),
        failing: AtomicBool::new(false),
    });
    let hub = hub_over(store.clone());
    kept_prompts(
        &hub,
        store.as_ref(),
        "session-unsettled",
        &[("run-kept", "")],
    );
    store.failing.store(true, Ordering::SeqCst);

    let state = reopen_withdrawing(&hub, "session-unsettled", &["run-kept"])
        .unwrap()
        .state;
    assert!(
        state
            .recovery
            .as_ref()
            .is_none_or(|recovery| recovery.redelivered_runs.is_empty()),
        "{:?}",
        state.recovery
    );
    assert!(state.active_runs.is_empty(), "{:?}", state.active_runs);
    assert_eq!(open_ids(&store.runs, "session-unsettled"), ["run-kept"]);
}

#[test]
fn a_reopen_withdrawing_an_unknown_run_is_refused_before_any_prompt_is_sent() {
    let runs = Arc::new(MemoryRuns::default());
    let hub = hub_over(runs.clone());
    kept_prompts(&hub, runs.as_ref(), "session-typo", &[("run-kept", "")]);

    let refused = match reopen_withdrawing(&hub, "session-typo", &["run-kpet"]) {
        Err(err) => err,
        Ok(_) => panic!("a reopen withdrawing run-kpet was accepted"),
    };
    assert!(
        matches!(refused, HubError::UnknownWithdrawal(_)),
        "{refused:?}"
    );
    assert!(refused.to_string().contains("run-kpet"), "{refused}");
    assert!(hub.session(&"session-typo".into()).is_err());
    assert_eq!(open_ids(runs.as_ref(), "session-typo"), ["run-kept"]);
}
