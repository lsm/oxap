use std::sync::Mutex;

use crossbeam_channel::{bounded, select_biased, Sender};
use oxap_adapter::{
    refuse_unadvertised_controls, runtime::Runtime, subscriber::Subscriber, Error, EventStream,
    UnsupportedControl,
};
use oxap_protocol::{
    Admission, EffectiveDeliveryMode, EnvelopeType, MessageRole, MessageSubmitRequest,
    MessageSubmitResponse, RequestedDeliveryMode, RunId, RunStatus, SessionState, SubmissionId,
    FEATURE_SKILL_SELECTION,
};

use crate::client::Client;
use crate::events::RunEvents;
use crate::native::{Command, ImageContent, COMMAND_PROMPT, EVENT_AGENT_SETTLED};
use crate::process::Process;
use crate::rpc::Inbound;

#[derive(Default)]
pub(crate) struct Turns {
    pub(crate) command: Mutex<()>,
    active: Mutex<Option<Turn>>,
}

struct Turn {
    id: RunId,
    events: RunEvents,
    subscriber: Subscriber,
    started: Option<Sender<SubmissionId>>,
}

fn prepare(request: &MessageSubmitRequest) -> Result<Command, Error> {
    refuse_unadvertised_controls(request, &[])?;
    if request.skill_choice.is_some() {
        return Err(Error::UnsupportedControl(Box::new(
            UnsupportedControl::unadvertised(FEATURE_SKILL_SELECTION),
        )));
    }
    if request.session_id.as_str().is_empty()
        || request.target_run_id.is_some()
        || !matches!(request.delivery.as_str(), "" | "auto")
    {
        return Err(Error::InvalidSubmission);
    }
    let mut texts = Vec::new();
    let mut command = Command::of(COMMAND_PROMPT);
    for message in &request.messages {
        if message.role != MessageRole::USER {
            return Err(Error::UnsupportedInput);
        }
        if let Some(text) = message.content.text() {
            texts.push(text);
            continue;
        }
        for part in message.content.parts().ok_or(Error::UnsupportedInput)? {
            match part.part_type.as_str() {
                "text" => texts.push(part.text),
                "image" => {
                    let image = part
                        .image
                        .filter(|image| !image.data.is_empty() && !image.media_type.is_empty())
                        .ok_or(Error::UnsupportedInput)?;
                    command.images.push(ImageContent {
                        kind: "image".into(),
                        data: image.data,
                        mime_type: image.media_type,
                    });
                }
                _ => return Err(Error::UnsupportedInput),
            }
        }
    }
    let prompt = texts.join("\n\n");
    if texts.is_empty() || prompt.starts_with('/') {
        return Err(Error::UnsupportedInput);
    }
    command.message = Some(prompt);
    command.streaming_behavior = "steer".into();
    Ok(command)
}

impl Turns {
    pub(crate) fn active_id(&self) -> Option<RunId> {
        self.active
            .lock()
            .unwrap()
            .as_ref()
            .map(|run| run.id.clone())
    }

    pub(crate) fn submit(
        &self,
        process: &Process,
        runtime: &Runtime,
        state: SessionState,
        request: MessageSubmitRequest,
    ) -> Result<(MessageSubmitResponse, EventStream), Error> {
        let command = prepare(&request)?;
        let gate = self.command.lock().unwrap();
        if process.is_closed() {
            return Err(Error::SessionClosed);
        }
        if state.session_id != request.session_id {
            return Err(Error::RunNotFound);
        }
        let subscriber = Subscriber::new(256);
        let (started, start) = bounded(1);
        let run_id;
        let message_ids;
        {
            let mut active = self.active.lock().unwrap();
            if active.is_some() {
                return Err(Error::RunActive);
            }
            message_ids = request
                .messages
                .into_iter()
                .map(|m| {
                    m.id.filter(|id| !id.as_str().is_empty())
                        .unwrap_or_else(|| runtime.new_id("message").into())
                })
                .collect();
            run_id = RunId::from(runtime.new_id("run"));
            *active = Some(Turn {
                id: run_id.clone(),
                events: RunEvents::new(state.session_id.clone(), run_id.clone(), runtime.clone())
                    .with_model(state.current_model_id.clone()),
                subscriber: subscriber.clone(),
                started: Some(started),
            });
        }
        if let Err(error) = process.call(&command, false) {
            let _ = process.close();
            return Err(Error::harness(error));
        }
        drop(gate);
        let submission_id = start.recv().map_err(|_| {
            Error::harness(
                process
                    .err()
                    .unwrap_or_else(|| "Pi run did not start".into()),
            )
        })?;
        Ok((
            MessageSubmitResponse {
                session_id: state.session_id,
                accepted: true,
                submission_id,
                requested_delivery: RequestedDeliveryMode::AUTO,
                effective_delivery: EffectiveDeliveryMode::START,
                delivery_resolution: "session_idle".into(),
                admission: Admission::STARTED,
                run_id: Some(run_id),
                status: RunStatus::RUNNING,
                model_id: state.current_model_id,
                message_ids,
                ..MessageSubmitResponse::default()
            },
            subscriber.stream(),
        ))
    }

    pub(crate) fn observe(&self, process: &Process) {
        let inbound = process.inbound();
        let done = process.read_done();
        loop {
            select_biased! {
                recv(inbound) -> message => match message {
                    Ok(Inbound::Barrier(_)) => {}
                    Ok(Inbound::Event(event)) => {
                        let settled = event.kind == EVENT_AGENT_SETTLED;
                        let mut active = self.active.lock().unwrap();
                        if let Some(run) = active.as_mut() {
                            if let Ok(events) = run.events.observe(event) {
                                for event in events {
                                    let terminal = matches!(
                                        event.envelope_type.as_str(),
                                        "run.completed" | "run.failed" | "run.cancelled"
                                    );
                                    run.subscriber.offer(event, terminal);
                                }
                                if let Some(id) = run.events.take_submission_id() {
                                    if let Some(ready) = run.started.take() {
                                        let _ = ready.send(id);
                                    }
                                }
                                if settled {
                                    *active = None;
                                }
                                continue;
                            }
                        } else if settled {
                            continue;
                        }
                        drop(active);
                        process.reject_observation();
                        break;
                    }
                    _ => {
                        process.reject_observation();
                        break;
                    }
                },
                recv(done) -> _ => break,
            }
        }
        if let Some(mut run) = self.active.lock().unwrap().take() {
            let message = process.err().unwrap_or_else(|| "Pi process exited".into());
            if let Ok(events) = run.events.process_exit(message) {
                for event in events {
                    let terminal = event.envelope_type == EnvelopeType::RUN_FAILED;
                    run.subscriber.offer(event, terminal);
                }
            }
            run.subscriber.close();
        }
    }
}
