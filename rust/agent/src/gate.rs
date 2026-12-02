use oxap_provider::ToolCall;

pub const REJECTED: &str = "Tool execution rejected by user";

pub trait Gate: Send + Sync {
    fn approves(&self, call: &ToolCall) -> bool;
}

#[cfg(unix)]
pub struct Permission {
    engine: std::sync::Mutex<oxap_tools::permission::Engine>,
}

#[cfg(unix)]
impl Permission {
    pub fn new(engine: oxap_tools::permission::Engine) -> Self {
        Permission {
            engine: std::sync::Mutex::new(engine),
        }
    }

    pub fn declare(self, _name: impl Into<String>, _operation: oxap_tools::permission::Operation) -> Self {
        self
    }
}

#[cfg(unix)]
impl Gate for Permission {
    fn approves(&self, call: &ToolCall) -> bool {
        use oxap_tools::permission::Approval;
        let mut engine = self
            .engine
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        matches!(
            engine.approve(&call.name, &call.arguments),
            Approval::Approve | Approval::ApproveAlways
        )
    }
}
