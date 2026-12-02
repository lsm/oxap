use oxap_provider::ToolCall;

pub const REJECTED: &str = "Tool execution rejected by user";

pub trait Gate: Send + Sync {
    fn approves(&self, call: &ToolCall) -> bool;
}

#[cfg(unix)]
pub struct Permission {
    engine: std::sync::Mutex<oxap_tools::permission::Engine>,
    operations: std::collections::HashMap<String, oxap_tools::permission::Operation>,
}

#[cfg(unix)]
impl Permission {
    pub fn new(engine: oxap_tools::permission::Engine) -> Self {
        Permission {
            engine: std::sync::Mutex::new(engine),
            operations: std::collections::HashMap::new(),
        }
    }

    pub fn declare(
        mut self,
        name: impl Into<String>,
        operation: oxap_tools::permission::Operation,
    ) -> Self {
        self.operations.insert(name.into(), operation);
        self
    }
}

#[cfg(unix)]
impl Gate for Permission {
    fn approves(&self, call: &ToolCall) -> bool {
        use oxap_tools::permission::{Approval, Operation};
        let operation = self
            .operations
            .get(&call.name)
            .copied()
            .or_else(|| oxap_tools::tool::operation(&call.name))
            .unwrap_or(Operation::Unknown);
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
