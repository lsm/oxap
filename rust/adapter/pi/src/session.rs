use std::sync::Arc;

use crossbeam_channel::select;
use futures_channel::oneshot;
use oxap_adapter::runtime::Runtime;
use oxap_adapter::{
    BoxFuture, Error, EventStream, InteractionResolution, Recovery, ResumeRequest,
    Session as SessionContract, SubmitRequest,
};
use oxap_protocol::{
    MessageSubmitResponse, RunCancelResponse, RunId, SessionId, SessionState, SessionStatus,
};
use serde::Deserialize;

use crate::client::Client;
use crate::native::{decode_strict, validate_state, Command, SessionState as NativeState};
use crate::process::Process;
use crate::reopen::encode_binding;
use crate::rpc::Inbound;

pub(crate) async fn off_thread<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    let (reply, result) = oneshot::channel();
    std::thread::Builder::new()
        .spawn(move || {
            let _ = reply.send(work());
        })
        .map_err(Error::harness)?;
    result.await.map_err(Error::harness)?
}

pub(crate) struct Session {
    process: Arc<Process>,
    native_id: String,
    binding: Option<String>,
    state: SessionState,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Model {
    id: String,
    name: String,
    provider: String,
}

fn model_id(state: &NativeState) -> String {
    let model: Model = state
        .model
        .as_ref()
        .and_then(|raw| serde_json::from_str(raw.get()).ok())
        .unwrap_or_default();
    match (model.id.is_empty(), model.provider.is_empty()) {
        (true, _) => model.name,
        (_, true) => model.id,
        _ => format!("{}/{}", model.provider, model.id),
    }
}

impl Session {
    pub(crate) fn open(
        process: Arc<Process>,
        initial: NativeState,
        id: SessionId,
        runtime: &Runtime,
    ) -> Result<Self, Error> {
        if initial.is_streaming {
            let _ = process.close();
            return Err(Error::harness(
                "pi adapter: initial state is already streaming",
            ));
        }
        let state = SessionState {
            session_id: if id.as_str().is_empty() {
                runtime.new_id("session").into()
            } else {
                id
            },
            status: SessionStatus::IDLE,
            current_model_id: model_id(&initial),
            updated_at_ms: runtime.now_ms(),
            ..SessionState::default()
        };
        let binding = encode_binding(&initial.session_id, initial.session_file);
        let session = Self {
            process,
            native_id: initial.session_id,
            binding,
            state,
        };
        let process = session.process.clone();
        let inbound = process.inbound();
        let done = process.done();
        std::thread::Builder::new()
            .spawn(move || loop {
                select! {
                    recv(done) -> _ => break,
                    recv(inbound) -> message => match message {
                        Ok(Inbound::Barrier(_)) => {}
                        _ => {
                            process.reject_observation();
                            break;
                        }
                    }
                }
            })
            .map_err(Error::harness)?;
        Ok(session)
    }
}

impl SessionContract for Session {
    fn submit(&self, _: SubmitRequest) -> BoxFuture<'_, (MessageSubmitResponse, EventStream)> {
        Box::pin(async { Err(Error::UnsupportedInput) })
    }

    fn state(&self) -> BoxFuture<'_, SessionState> {
        let process = self.process.clone();
        let native_id = self.native_id.clone();
        let state = self.state.clone();
        Box::pin(off_thread(move || {
            if process.is_closed() {
                return Err(Error::SessionClosed);
            }
            let command = Command {
                kind: "get_state".into(),
                ..Command::default()
            };
            let raw = process
                .call(&command, true)
                .map_err(|error| {
                    Error::harness(process.err().unwrap_or_else(|| error.to_string()))
                })?
                .ok_or_else(|| Error::harness("pi adapter: get_state returned no state"))?;
            if let Some(error) = process.err() {
                return Err(Error::harness(error));
            }
            let native: NativeState = decode_strict(raw.get()).map_err(Error::harness)?;
            validate_state(&native).map_err(Error::harness)?;
            if native.session_id != native_id || native.is_streaming {
                let _ = process.close();
                return Err(Error::harness(
                    "pi adapter: native session changed or started streaming",
                ));
            }
            Ok(state)
        }))
    }

    fn resolve(&self, _: InteractionResolution) -> BoxFuture<'_, ()> {
        Box::pin(async { Err(Error::InteractionNotFound) })
    }

    fn cancel(&self, _: RunId) -> BoxFuture<'_, RunCancelResponse> {
        Box::pin(async { Err(Error::RunNotFound) })
    }

    fn resume(&self, _: ResumeRequest) -> BoxFuture<'_, (Recovery, EventStream)> {
        Box::pin(async { Err(Error::RunNotFound) })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        let process = self.process.clone();
        Box::pin(off_thread(move || process.close().map_err(Error::harness)))
    }

    fn native_session_id(&self) -> Option<String> {
        self.binding.clone()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.process.close();
    }
}
