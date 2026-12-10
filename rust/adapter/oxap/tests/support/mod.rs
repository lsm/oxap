use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use crossbeam_channel::{unbounded, Receiver};
use oxap_agent::{Config, Streamer, TurnRequest};
use oxap_provider::{
    AssistantBlock, AssistantMessage, ContentPart, Event, Model, StopReason, StreamOptions,
    TextPart, ToolCall, Usage,
};

pub const MODEL: &str = "local/openai-completions@m";

pub enum Turn {
    Reply(Vec<Event>),
    Hold(Vec<Event>),
}

struct Scripted(Mutex<std::vec::IntoIter<Turn>>);

impl Streamer for Scripted {
    fn stream(&self, _: TurnRequest, done: Receiver<()>) -> Receiver<Event> {
        let turn = self.0.lock().unwrap().next().expect("a scripted turn");
        let (out, events) = unbounded();
        thread::spawn(move || {
            let (sent, hold) = match turn {
                Turn::Reply(sent) => (sent, false),
                Turn::Hold(sent) => (sent, true),
            };
            for event in sent {
                out.send(event).unwrap();
            }
            if hold {
                let _ended = done.recv();
            }
        });
        events
    }
}

pub fn message(stop_reason: StopReason, content: Vec<AssistantBlock>) -> AssistantMessage {
    AssistantMessage {
        content,
        api: "openai-completions".into(),
        provider: "local".into(),
        model: "m".into(),
        usage: Usage {
            input_tokens: 5,
            output_tokens: 2,
            cache_read_tokens: 3,
            ..Usage::default()
        },
        stop_reason,
        timestamp: 0,
    }
}

pub fn says(text: &str) -> Event {
    Event::TextDelta {
        content_index: 0,
        delta: text.into(),
        partial: message(StopReason::Stop, Vec::new()),
    }
}

pub fn done(stop_reason: StopReason, text: &str) -> Event {
    let block = AssistantBlock::Text(TextPart { text: text.into() });
    Event::Done {
        message: message(stop_reason, vec![block]),
    }
}

pub fn calls(arguments: &str) -> Turn {
    calls_to("Read", arguments)
}

pub fn calls_to(name: &str, arguments: &str) -> Turn {
    let call = ToolCall {
        id: "call-1".into(),
        name: name.into(),
        arguments: arguments.into(),
        thought_signature: None,
    };
    let message = message(StopReason::ToolUse, vec![AssistantBlock::ToolCall(call)]);
    Turn::Reply(vec![Event::Done { message }])
}

pub fn answers(text: &str) -> Turn {
    Turn::Reply(vec![says(text), done(StopReason::Stop, text)])
}

pub fn text_part(text: &str) -> ContentPart {
    ContentPart::Text(TextPart { text: text.into() })
}

pub fn config(turns: Vec<Turn>) -> Config {
    Config {
        model: Model {
            id: "m".into(),
            api: "openai-completions".into(),
            provider: "local".into(),
            ..Model::default()
        },
        system_prompt: None,
        streamer: std::sync::Arc::new(Scripted(Mutex::new(turns.into_iter()))),
        options: StreamOptions::default(),
        tools: Vec::new(),
        compact_tool_output: false,
        max_iterations: 0,
        retry_delay: Duration::from_millis(1),
        max_retry_delay: Duration::from_millis(1),
        first_byte_timeout: Duration::ZERO,
        idle_timeout: Duration::ZERO,
        compactor: None,
        gate: None,
        steering_messages: None,
        follow_up_messages: None,
        prompts_are_steering: false,
        notice: None,
        transform_context: None,
        convert_to_llm: None,
        next_model: None,
        tool_output_middleware: None,
        rewrite_tool_args: None,
        raise_max_tokens_on_cut_off: false,
        api_key: None,
        get_api_key: None,
        session_id: None,
        thinking_budgets: None,
    }
}
