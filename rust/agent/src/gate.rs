use oxap_provider::ToolCall;

pub const REJECTED: &str = "Tool execution rejected by user";

pub trait Gate: Send + Sync {
    fn approves(&self, call: &ToolCall) -> bool;
}

#[cfg(unix)]
impl Gate for std::sync::Mutex<oxap_tools::permission::Engine> {
    fn approves(&self, call: &ToolCall) -> bool {
        use oxap_tools::permission::Approval;
        let mut engine = self
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        matches!(
            engine.approve(&call.name, &call.arguments),
            Approval::Approve | Approval::ApproveAlways
        )
    }
}
