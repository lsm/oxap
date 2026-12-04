use serde::Deserialize;
use serde_json::value::RawValue;

use crate::native::{
    decode_strict, ignored_event, Event, EVENT_AGENT_END, EVENT_AGENT_SETTLED, EVENT_AGENT_START,
};

#[derive(Debug)]
pub enum LifecycleNotice {
    Started,
    Event(Event),
    Retrying,
    Settled(Option<Vec<Box<RawValue>>>),
    Failed { code: &'static str, message: String },
}

enum Phase {
    AwaitingStart(Vec<Event>),
    Running {
        candidate: Option<Vec<Box<RawValue>>>,
    },
    Terminal,
}

pub struct RunLifecycle {
    phase: Phase,
}

impl Default for RunLifecycle {
    fn default() -> Self {
        Self {
            phase: Phase::AwaitingStart(Vec::new()),
        }
    }
}

#[derive(Deserialize)]
struct AgentEnd {
    messages: Option<Vec<Box<RawValue>>>,
    #[serde(rename = "willRetry")]
    will_retry: Option<bool>,
}

#[derive(Deserialize)]
struct AgentSettled {
    #[serde(rename = "aborted")]
    _aborted: Option<bool>,
}

impl RunLifecycle {
    pub fn observe(&mut self, event: Event) -> Vec<LifecycleNotice> {
        let mut notices = Vec::new();
        match &mut self.phase {
            Phase::Terminal => {}
            Phase::AwaitingStart(pending) => match event.kind.as_str() {
                EVENT_AGENT_START => {
                    let pending = std::mem::take(pending);
                    self.phase = Phase::Running { candidate: None };
                    notices.push(LifecycleNotice::Started);
                    for event in pending {
                        self.apply_running(event, &mut notices);
                    }
                }
                EVENT_AGENT_SETTLED => notices.push(self.fail(
                    "pi_invalid_lifecycle",
                    "agent_settled arrived without agent_start",
                )),
                _ => pending.push(event),
            },
            Phase::Running { .. } => self.apply_running(event, &mut notices),
        }
        notices
    }

    fn apply_running(&mut self, event: Event, notices: &mut Vec<LifecycleNotice>) {
        let Phase::Running { candidate } = &mut self.phase else {
            return;
        };
        let notice = match event.kind.as_str() {
            EVENT_AGENT_START => self.fail("pi_invalid_lifecycle", "duplicate agent_start"),
            EVENT_AGENT_END => match decode_strict::<AgentEnd>(&event.raw) {
                Ok(end) if end.will_retry == Some(true) => {
                    *candidate = None;
                    LifecycleNotice::Retrying
                }
                Ok(end) => {
                    *candidate = Some(end.messages.unwrap_or_default());
                    return;
                }
                Err(error) => self.fail("pi_invalid_event", error),
            },
            EVENT_AGENT_SETTLED => match decode_strict::<AgentSettled>(&event.raw) {
                Ok(_) => {
                    let end = candidate.take();
                    self.phase = Phase::Terminal;
                    LifecycleNotice::Settled(end)
                }
                Err(error) => self.fail("pi_invalid_event", error),
            },
            kind if ignored_event(kind) => return,
            _ => LifecycleNotice::Event(event),
        };
        notices.push(notice);
    }

    fn fail(&mut self, code: &'static str, message: impl Into<String>) -> LifecycleNotice {
        self.phase = Phase::Terminal;
        LifecycleNotice::Failed {
            code,
            message: message.into(),
        }
    }
}
