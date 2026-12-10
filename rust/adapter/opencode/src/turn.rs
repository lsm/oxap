use std::collections::BTreeSet;
use std::sync::Mutex;

use oxap_adapter::{runtime::Runtime, subscriber::Subscriber, Error, EventStream};
use oxap_protocol::{
    ActiveRun, Envelope, EnvelopeType, RunId, RunStatus, SessionState, SessionStatus,
};

use crate::client::{Error as ClientError, Subscription};
use crate::content::Parts;
use crate::events::{RunEvents, RunOutput};
use crate::native::{observe_run, Event, RunObservation};
use crate::steps::Steps;

use crate::tools::Tools;

pub(crate) struct Turn {
    pub(crate) run_id: RunId,
    inbox_id: String,
    admitted: bool,
    reducer: RunEvents,
    output: RunOutput,
    parts: Parts,
    tools: Tools,
    steps: Steps,
    subscriber: Subscriber,
}

impl Turn {
    pub(crate) fn new(
        state: &SessionState,
        run_id: RunId,
        inbox_id: String,
        revision: String,
        runtime: Runtime,
    ) -> (Self, EventStream) {
        let subscriber = Subscriber::new(64);
        let stream = subscriber.stream();
        let reducer = RunEvents::new(
            state.session_id.clone(),
            run_id.clone(),
            inbox_id.clone(),
            state.current_model_id.clone(),
            revision,
            runtime,
        );
        (
            Self {
                run_id,
                inbox_id,
                admitted: false,
                reducer,
                output: RunOutput::default(),
                parts: Parts::default(),
                tools: Tools::default(),
                steps: Steps::default(),
                subscriber,
            },
            stream,
        )
    }

    pub(crate) fn admission_failed(mut self, error: ClientError) -> Result<(), Error> {
        let (code, settled_by) = match &error {
            ClientError::ForeignAdmission { .. } => ("opencode_foreign_admission", ""),
            ClientError::Native(crate::native::Error::Api(_)) => {
                ("opencode_admission_ambiguous", "")
            }
            _ => ("opencode_admission_ambiguous", "inferred"),
        };
        let failure = self.reducer.fail(code, error.to_string(), settled_by)?;
        self.publish(Ok(failure));
        Ok(())
    }

    fn observe(
        &mut self,
        event: &Event,
        observation: Option<RunObservation>,
    ) -> Result<Option<Envelope>, Error> {
        if self.reducer.running() {
            match self.tools.observe(event, &mut self.reducer) {
                Ok(actions) => self.publish_actions(actions),
                Err(failure) => {
                    self.settle_tools(true)?;
                    return self.reducer.fail(failure.code, failure.message, "");
                }
            }
            if let Err(error) = self.steps.observe(event, &mut self.output) {
                self.settle_tools(true)?;
                return self
                    .reducer
                    .fail("opencode_invalid_step_event", error.to_string(), "");
            }
            if let Some(part) = self.parts.observe(event).map_err(Error::harness)? {
                return self.reducer.delta(part).map(Some);
            }
        }
        let Some(observation) = observation else {
            return Ok(None);
        };
        if let RunObservation::InboxDelivered { inbox_id } = &observation {
            if self.reducer.running() && inbox_id != &self.inbox_id {
                return self.abort(
                    "opencode_delivery_replaced",
                    "OpenCode delivered another inbox item before settling this run".into(),
                );
            }
        }
        if self.reducer.running() {
            match observation {
                RunObservation::ExecutionSucceeded | RunObservation::ExecutionFailed(_)
                    if self.steps.failure.is_some() =>
                {
                    return self.settle_failed_step("");
                }
                RunObservation::ExecutionSucceeded => {
                    self.settle_tools(false)?;
                    self.output.content = self.parts.content();
                }
                RunObservation::ExecutionFailed(_)
                | RunObservation::ExecutionInterrupted { .. } => {
                    self.settle_tools(true)?;
                }
                _ => {}
            }
        }
        self.reducer.observe(observation, &self.output)
    }

    fn publish_actions(&self, actions: Vec<Envelope>) {
        for action in actions {
            self.subscriber.offer(action, false);
        }
    }

    fn settle_tools(&mut self, cancelled: bool) -> Result<(), Error> {
        let actions = self.tools.settle(&mut self.reducer, cancelled)?;
        self.publish_actions(actions);
        Ok(())
    }

    fn settle_failed_step(&mut self, settled_by: &str) -> Result<Option<Envelope>, Error> {
        self.settle_tools(false)?;
        let Some(failure) = self.steps.failure.take() else {
            return Ok(None);
        };
        self.reducer.fail_with_retry(
            "opencode_step_failed",
            failure.message,
            settled_by,
            failure.retry_after_ms,
        )
    }

    fn infer_completion(&mut self) -> Result<Option<Envelope>, Error> {
        if self.steps.failure.is_some() {
            return self.settle_failed_step("inferred");
        }
        self.settle_tools(false)?;
        self.output.content = self.parts.content();
        self.reducer.complete_inferred(&self.output)
    }

    fn abort(&mut self, code: &str, message: String) -> Result<Option<Envelope>, Error> {
        self.settle_tools(true)?;
        self.reducer.abort(code, message)
    }

    fn publish(&mut self, reduced: Result<Option<Envelope>, Error>) -> bool {
        match reduced {
            Ok(Some(mut event)) => {
                let terminal = event.envelope_type == EnvelopeType::RUN_COMPLETED
                    || event.envelope_type == EnvelopeType::RUN_FAILED;
                if terminal {
                    self.steps.attach_cost(&mut event);
                }
                self.subscriber.offer(event, terminal);
                terminal
            }
            Ok(None) => false,
            Err(error) => {
                self.subscriber.fail(error);
                true
            }
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.subscriber.close();
    }
}

#[derive(Default)]
pub(crate) struct Turns {
    pub(crate) active: Option<Turn>,
    pub(crate) queued: Option<Turn>,
}

impl Turns {
    pub(crate) fn mark_admitted(&mut self, id: &RunId) {
        for turn in [&mut self.active, &mut self.queued].into_iter().flatten() {
            if &turn.run_id == id {
                turn.admitted = true;
            }
        }
    }

    pub(crate) fn project(&self, state: &mut SessionState) {
        if let Some(turn) = self.active.as_ref().filter(|turn| turn.admitted) {
            state.active_run_id = Some(turn.run_id.clone());
            state.status = SessionStatus::RUNNING;
            state.active_runs.push(ActiveRun {
                run_id: turn.run_id.clone(),
                status: RunStatus::RUNNING,
                relationship: "primary".into(),
                ..ActiveRun::default()
            });
        }
        if let Some(turn) = self.queued.as_ref().filter(|turn| turn.admitted) {
            if state.active_run_id.is_none() {
                state.status = SessionStatus::QUEUED;
            }
            state.active_runs.push(ActiveRun {
                run_id: turn.run_id.clone(),
                status: RunStatus::QUEUED,
                relationship: "primary".into(),
                queue_position: Some(1),
                ..ActiveRun::default()
            });
        }
    }

    fn observe(
        &mut self,
        event: &Event,
        observation: Result<Option<RunObservation>, crate::native::Error>,
    ) {
        let slot = match &observation {
            Ok(Some(RunObservation::InboxDelivered { inbox_id }))
                if self
                    .queued
                    .as_ref()
                    .is_some_and(|turn| &turn.inbox_id == inbox_id) =>
            {
                if let Some(mut previous) = self.active.take() {
                    let terminal = if previous.reducer.running() {
                        previous.infer_completion()
                    } else {
                        previous.abort(
                            "opencode_delivery_replaced",
                            "OpenCode delivered the queued prompt before the active prompt started"
                                .into(),
                        )
                    };
                    previous.publish(terminal);
                }
                self.active = self.queued.take();
                &mut self.active
            }
            Ok(Some(RunObservation::InboxCancelled { inbox_id }))
                if self
                    .queued
                    .as_ref()
                    .is_some_and(|turn| &turn.inbox_id == inbox_id) =>
            {
                &mut self.queued
            }
            _ => &mut self.active,
        };
        if let Some(turn) = slot {
            let reduced = observation
                .map_err(Error::harness)
                .and_then(|observation| turn.observe(event, observation))
                .or_else(|error| turn.abort("opencode_invalid_run_event", error.to_string()));
            if turn.publish(reduced) {
                *slot = None;
            }
        }
    }
}

pub(crate) fn watch(mut subscription: Subscription, turns: &Mutex<Turns>) {
    let mut unprompted = BTreeSet::new();
    let closed = loop {
        let event = match subscription.next_event() {
            Ok(event) => event,
            Err(error) => break error,
        };
        let observation = observe_run(&event);
        match &observation {
            Ok(Some(RunObservation::InboxEnqueued {
                inbox_id,
                item_type,
            })) if item_type != "user" => {
                unprompted.insert(inbox_id.clone());
                continue;
            }
            Ok(Some(
                RunObservation::InboxDelivered { inbox_id }
                | RunObservation::InboxCancelled { inbox_id },
            )) if unprompted.remove(inbox_id) => {
                continue;
            }
            _ => {}
        }
        turns.lock().unwrap().observe(&event, observation);
    };
    let mut turns = turns.lock().unwrap();
    for (slot, code) in [
        (turns.active.take(), "opencode_event_stream_closed"),
        (turns.queued.take(), "queue_dropped"),
    ] {
        if let Some(mut turn) = slot {
            let failure = turn.abort(code, closed.to_string());
            turn.publish(failure);
        }
    }
}
