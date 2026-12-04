use oxap_provider::ToolCall;
#[cfg(unix)]
use oxap_tools::permission::{Approval, Engine, Operation};

pub const REJECTED: &str = "Tool execution rejected by user";

pub trait Gate: Send + Sync {
    fn approves(&self, call: &ToolCall) -> bool;

    #[cfg(unix)]
    fn approves_operation(&self, _call: &ToolCall, _operation: Operation) -> bool {
        false
    }
}

#[cfg(unix)]
pub struct Permission {
    engine: std::sync::Mutex<Engine>,
    operations: std::collections::HashMap<String, Operation>,
}

#[cfg(unix)]
impl Permission {
    pub fn new(engine: Engine) -> Self {
        Permission {
            engine: std::sync::Mutex::new(engine),
            operations: std::collections::HashMap::new(),
        }
    }

    pub fn declare(mut self, name: impl Into<String>, operation: Operation) -> Self {
        self.operations.insert(name.into(), operation);
        self
    }
}

#[cfg(unix)]
impl Gate for Permission {
    fn approves(&self, call: &ToolCall) -> bool {
        let operation = self
            .operations
            .get(&call.name)
            .copied()
            .or_else(|| oxap_tools::tool::operation(&call.name))
            .unwrap_or(Operation::Unknown);
        self.approves_operation(call, operation)
    }

    fn approves_operation(&self, call: &ToolCall, operation: Operation) -> bool {
        let mut engine = self
            .engine
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        matches!(
            engine.approve_tool(operation, &call.name, &call.arguments),
            Approval::Approve | Approval::ApproveAlways
        )
    }
}
