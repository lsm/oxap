use crossbeam_channel::Receiver;
use oxap_provider::Message;

pub const COMPACTED_REQUEST: &str = "The conversation was compacted in the middle of this task. Carry on with the task from where it stopped, using the summary above.";

#[derive(Clone, Debug, PartialEq)]
pub enum Compaction {
    Completed {
        summary: String,
        history: Vec<Message>,
        transcript: Option<String>,
    },
    Cancelled,
    Failed(String),
}

pub trait Compactor: Send + Sync {
    fn due(&self, history: &[Message]) -> bool;
    fn compact(&self, history: &[Message], done: Receiver<()>) -> Compaction;
}
