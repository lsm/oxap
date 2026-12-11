use std::path::Path;
use std::sync::Arc;

use crossbeam_channel::{bounded, Sender};
use oxap_adapter::{Error, InteractionResolution, UnsupportedControl, CONTROL_UNSATISFIABLE};
use oxap_agent::{Gate, Permission};
use oxap_protocol::{PermissionChoice, PermissionRequestedPayload};
use oxap_provider::ToolCall;
use oxap_tools::permission::{Approval, Call, Engine, Operation};

use crate::input;

pub(crate) const FEATURE_PERMISSIONS: &str = "action.permissions";

const CHOICES: [(&str, &str, Approval); 4] = [
    ("approve", "Allow once", Approval::Approve),
    ("approve_always", "Always allow", Approval::ApproveAlways),
    ("deny", "Deny", Approval::Reject),
    ("reject_always", "Always deny", Approval::RejectAlways),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PermissionMode {
    #[default]
    Bypass,
    Ask,
}

impl PermissionMode {
    pub(crate) fn named(name: &str) -> Option<Self> {
        match name {
            "bypass" => Some(Self::Bypass),
            "ask" => Some(Self::Ask),
            _ => None,
        }
    }
}

pub(crate) struct Ask {
    pub(crate) call: Call,
    pub(crate) answer: Sender<Approval>,
}

fn ask(asks: &Sender<Ask>, call: &Call) -> Approval {
    let (answer, answered) = bounded(1);
    let call = call.clone();
    if asks.send(Ask { call, answer }).is_err() {
        return Approval::Reject;
    }
    answered.recv().unwrap_or(Approval::Reject)
}

pub(crate) fn choices() -> Vec<PermissionChoice> {
    let choice = |(id, label, _): (&str, &str, Approval)| PermissionChoice {
        id: id.into(),
        label: label.into(),
        ..PermissionChoice::default()
    };
    CHOICES.map(choice).into()
}

pub(crate) fn grants(approval: Approval) -> bool {
    matches!(approval, Approval::Approve | Approval::ApproveAlways)
}

pub(crate) fn decide(
    asked: &PermissionRequestedPayload,
    resolution: &InteractionResolution,
) -> Result<(&'static str, Approval), Error> {
    let answer = match (&resolution.permission, &resolution.input) {
        (Some(answer), None) => answer,
        _ => return Err(Error::InvalidResolution),
    };
    if resolution.responded_by != asked.responded_by || answer.responded_by != asked.responded_by {
        return Err(Error::WrongResponder);
    }
    if answer.interaction_id != asked.interaction_id
        || answer.requested_by != asked.requested_by
        || answer.session_id != asked.session_id
        || answer.run_id != asked.run_id
        || resolution.run_id != asked.run_id
    {
        return Err(Error::InvalidResolution);
    }
    if answer.updated_arguments_json.is_some() {
        return Err(Error::UnsupportedControl(Box::new(UnsupportedControl {
            feature: FEATURE_PERMISSIONS.into(),
            reason: CONTROL_UNSATISFIABLE,
            field: "updated_arguments_json".into(),
            ..UnsupportedControl::default()
        })));
    }
    CHOICES
        .iter()
        .find(|(id, _, approval)| *id == answer.choice_id && grants(*approval) == answer.granted)
        .map(|(id, _, approval)| (*id, *approval))
        .ok_or(Error::InvalidResolution)
}

struct SessionGate {
    asks_input: bool,
    host: Option<Arc<dyn Gate>>,
    session: Permission,
}

impl Gate for SessionGate {
    fn approves(&self, call: &ToolCall) -> bool {
        self.asks_input && call.name == input::TOOL
            || self.host.as_ref().is_none_or(|host| host.approves(call))
                && self.session.approves(call)
    }

    fn approves_operation(&self, call: &ToolCall, operation: Operation) -> bool {
        let host = self.host.as_ref();
        host.is_none_or(|host| host.approves_operation(call, operation))
            && self.session.approves_operation(call, operation)
    }
}

pub(crate) fn gate(
    mode: PermissionMode,
    workspace_root: &str,
    store: Option<&Path>,
    host: Option<Arc<dyn Gate>>,
    asks: Sender<Ask>,
    asks_input: bool,
) -> Arc<dyn Gate> {
    let engine = match store {
        Some(store) => Engine::open(workspace_root, store)
            .unwrap_or_else(|_unreadable| Engine::new(workspace_root)),
        None => Engine::new(workspace_root),
    };
    let mut engine = engine.with_approver(move |call| ask(&asks, call));
    engine.set_bypass_all(mode == PermissionMode::Bypass);
    let session = Permission::new(engine);
    Arc::new(SessionGate {
        asks_input,
        host,
        session,
    })
}
