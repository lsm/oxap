use oxap_provider::{AssistantContent, ContentPart, StopReason};

pub const MAX_CUT_OFF_TOOL_TURNS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Failed,
    Answered,
    CalledTools,
}

pub fn turn_outcome(assistant: &AssistantContent, cut_off_tool_turns: usize) -> Outcome {
    match assistant.stop_reason {
        StopReason::Error | StopReason::Aborted => return Outcome::Failed,
        StopReason::ContentFilter => return Outcome::Answered,
        StopReason::Length if cut_off_tool_turns >= MAX_CUT_OFF_TOOL_TURNS => {
            return Outcome::Answered
        }
        _ => {}
    }
    if assistant
        .parts
        .iter()
        .any(|part| matches!(part, ContentPart::ToolCall(_)))
    {
        return Outcome::CalledTools;
    }
    Outcome::Answered
}
