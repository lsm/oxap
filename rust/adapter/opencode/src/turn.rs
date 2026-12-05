use std::collections::BTreeSet;
use std::sync::Mutex;

use futures_channel::mpsc;
use oxap_adapter::{runtime::Runtime, Error, EventStream};
use oxap_protocol::{Envelope, EnvelopeType, MessageContent, RunId, SessionState};
use serde::Deserialize;

use crate::client::{Error as ClientError, Subscription};
use crate::events::{RunEvents, RunOutput};
use crate::native::{
    decode_data, observe_run, Event, RunObservation, TYPE_STEP_ENDED, TYPE_TEXT_ENDED,
};

pub(crate) struct Turn {
    pub(crate) run_id: RunId,
    inbox_id: String,
    reducer: RunEvents,
    output: RunOutput,
    text: String,
    send: mpsc::Sender<Result<Envelope, Error>>,
}

impl Turn {
    pub(crate) fn new(
        state: &SessionState,
        run_id: RunId,
        inbox_id: String,
        revision: String,
        runtime: Runtime,
    ) -> (Self, EventStream) {
        let (send, stream) = mpsc::channel(2);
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
                reducer,
                output: RunOutput::default(),
                text: String::new(),
                send,
            },
            Box::pin(stream),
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
        if let Some(event) = self.reducer.fail(code, error.to_string(), settled_by)? {
            self.send.try_send(Ok(event)).map_err(Error::harness)?;
        }
        Ok(())
    }

    fn observe(
        &mut self,
        event: &Event,
        observation: Option<RunObservation>,
    ) -> Result<Option<Envelope>, Error> {
        if self.reducer.running() {
            match event.kind.as_str() {
                TYPE_TEXT_ENDED => {
                    #[derive(Deserialize)]
                    struct FinalText {
                        text: String,
                    }
                    let part: FinalText = decode_data(event).map_err(Error::harness)?;
                    self.text.push_str(&part.text);
                }
                TYPE_STEP_ENDED => {
                    #[derive(Deserialize)]
                    struct Finish {
                        finish: String,
                    }
                    self.output.stop_reason =
                        decode_data::<Finish>(event).map_err(Error::harness)?.finish;
                }
                _ => {}
            }
        }
        let Some(observation) = observation else {
            return Ok(None);
        };
        if let RunObservation::InboxDelivered { inbox_id } = &observation {
            if self.reducer.running() && inbox_id != &self.inbox_id {
                return self.reducer.abort(
                    "opencode_delivery_replaced",
                    "OpenCode delivered another inbox item before settling this run".into(),
                );
            }
        }
        if observation == RunObservation::ExecutionSucceeded && self.reducer.running() {
            self.output.content = MessageContent::from_text(&self.text);
        }
        self.reducer.observe(observation, &self.output)
    }
}

pub(crate) fn watch(mut subscription: Subscription, turn: &Mutex<Option<Turn>>) {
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
        let mut active = turn.lock().unwrap();
        let Some(current) = active.as_mut() else {
            continue;
        };
        let reduced = observation
            .map_err(Error::harness)
            .and_then(|observation| current.observe(&event, observation))
            .or_else(|error| {
                current
                    .reducer
                    .abort("opencode_invalid_run_event", error.to_string())
            });
        let terminal = match reduced {
            Ok(Some(envelope)) => {
                let terminal = envelope.envelope_type != EnvelopeType::RUN_STARTED;
                let _ = current.send.try_send(Ok(envelope));
                terminal
            }
            Ok(None) => false,
            Err(error) => {
                let _ = current.send.try_send(Err(error));
                true
            }
        };
        if terminal {
            *active = None;
        }
    };
    if let Some(mut current) = turn.lock().unwrap().take() {
        if let Some(envelope) = current
            .reducer
            .abort("opencode_event_stream_closed", closed.to_string())
            .transpose()
        {
            let _ = current.send.try_send(envelope);
        }
    }
}
