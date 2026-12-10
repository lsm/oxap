use std::path::Path;
use std::sync::Arc;

use oxap_agent::{Gate, Permission};
use oxap_provider::ToolCall;
use oxap_tools::permission::{Engine, Operation};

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

struct SessionGate {
    host: Option<Arc<dyn Gate>>,
    session: Permission,
}

impl Gate for SessionGate {
    fn approves(&self, call: &ToolCall) -> bool {
        self.host.as_ref().is_none_or(|host| host.approves(call)) && self.session.approves(call)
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
) -> Arc<dyn Gate> {
    let mut engine = match store {
        Some(store) => Engine::open(workspace_root, store)
            .unwrap_or_else(|_unreadable| Engine::new(workspace_root)),
        None => Engine::new(workspace_root),
    };
    engine.set_bypass_all(mode == PermissionMode::Bypass);
    let session = Permission::new(engine);
    Arc::new(SessionGate { host, session })
}
