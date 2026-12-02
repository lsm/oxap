use crate::chunk::calculate_cost;
use crate::events::{AssistantBlock, AssistantMessage, Event};
use crate::google_event::{parse_google_event, GooglePart};
use crate::types::{Model, StopReason, TextPart, ThinkingPart, ToolCall, Usage};

enum Open {
    Text(String),
    Thinking(String, String),
}

pub struct GoogleStream {
    model: Model,
    now: Box<dyn Fn() -> i64>,
    usage: Usage,
    stop_reason: StopReason,
    completed: Vec<AssistantBlock>,
    open: Option<Open>,
    calls: usize,
}

impl GoogleStream {
    pub fn new(model: Model, now: impl Fn() -> i64 + 'static) -> Self {
        GoogleStream {
            model,
            now: Box::new(now),
            usage: Usage::default(),
            stop_reason: StopReason::Stop,
            completed: Vec::new(),
            open: None,
            calls: 0,
        }
    }

    pub fn start(&self) -> Event {
        Event::Start {
            partial: self.partial(Vec::new()),
        }
    }

    pub fn push(&mut self, data: &str, out: &mut Vec<Event>) {
        let Some(event) = parse_google_event(data) else {
            return;
        };
        if event.input_tokens > 0 {
            self.usage.input_tokens = event.input_tokens;
        }
        if event.output_tokens > 0 {
            self.usage.output_tokens = event.output_tokens;
        }
        if event.total_tokens > 0 {
            self.usage.total_tokens = event.total_tokens;
        }
        if event.finish_reason.is_some() {
            self.stop_reason = event.stop_reason();
        }
        for part in event.parts {
            match part {
                GooglePart::Text {
                    text,
                    thinking,
                    thought_signature,
                } => self.text(text, thinking, thought_signature, out),
                GooglePart::ToolCall {
                    id,
                    name,
                    arguments,
                    thought_signature,
                } => {
                    self.close(out);
                    let id = id.unwrap_or_else(|| {
                        self.calls += 1;
                        format!("{name}_{}_{}", (self.now)(), self.calls)
                    });
                    self.call(id, name, arguments, thought_signature, out);
                }
            }
        }
    }

    pub fn finish(mut self, out: &mut Vec<Event>) {
        self.close(out);
        if self.usage.total_tokens == 0 {
            self.usage.total_tokens = self.usage.input_tokens + self.usage.output_tokens;
        }
        self.usage.cost = calculate_cost(&self.usage, &self.model.cost);
        if self.completed.is_empty() {
            self.completed
                .push(AssistantBlock::Text(TextPart::default()));
        }
        let content = std::mem::take(&mut self.completed);
        out.push(Event::Done {
            message: self.partial(content),
        });
    }

    fn text(
        &mut self,
        delta: String,
        thinking: bool,
        signature: Option<String>,
        out: &mut Vec<Event>,
    ) {
        if !matches!(
            (&self.open, thinking),
            (Some(Open::Text(_)), false) | (Some(Open::Thinking(..)), true)
        ) {
            self.close(out);
            let content_index = self.completed.len();
            let partial = self.partial(Vec::new());
            let (open, start) = match thinking {
                true => (
                    Open::Thinking(String::new(), String::new()),
                    Event::ThinkingStart {
                        content_index,
                        partial,
                    },
                ),
                false => (
                    Open::Text(String::new()),
                    Event::TextStart {
                        content_index,
                        partial,
                    },
                ),
            };
            self.open = Some(open);
            out.push(start);
        }
        match &mut self.open {
            Some(Open::Thinking(text, held)) => {
                text.push_str(&delta);
                held.push_str(signature.as_deref().unwrap_or_default());
            }
            Some(Open::Text(text)) => text.push_str(&delta),
            None => return,
        }
        let content_index = self.completed.len();
        let partial = self.partial(Vec::new());
        out.push(match thinking {
            true => Event::ThinkingDelta {
                content_index,
                delta,
                partial,
            },
            false => Event::TextDelta {
                content_index,
                delta,
                partial,
            },
        });
    }

    fn call(
        &mut self,
        id: String,
        name: String,
        arguments: String,
        thought_signature: Option<String>,
        out: &mut Vec<Event>,
    ) {
        let content_index = self.completed.len();
        out.push(Event::ToolCallStart {
            content_index,
            id: id.clone(),
            name: name.clone(),
            partial: self.partial(Vec::new()),
        });
        out.push(Event::ToolCallDelta {
            content_index,
            delta: arguments.clone(),
            partial: self.partial(Vec::new()),
        });
        let tool_call = ToolCall {
            id,
            name,
            arguments,
            thought_signature,
        };
        self.completed
            .push(AssistantBlock::ToolCall(tool_call.clone()));
        out.push(Event::ToolCallEnd {
            content_index,
            tool_call,
            partial: self.partial(Vec::new()),
        });
    }

    fn close(&mut self, out: &mut Vec<Event>) {
        let Some(open) = self.open.take() else {
            return;
        };
        let content_index = self.completed.len();
        let partial = self.partial(Vec::new());
        match open {
            Open::Text(text) => {
                self.completed
                    .push(AssistantBlock::Text(TextPart { text: text.clone() }));
                out.push(Event::TextEnd {
                    content_index,
                    text,
                    partial,
                });
            }
            Open::Thinking(thinking, signature) => {
                self.completed.push(AssistantBlock::Thinking(ThinkingPart {
                    thinking: thinking.clone(),
                    signature,
                }));
                out.push(Event::ThinkingEnd {
                    content_index,
                    thinking,
                    partial,
                });
            }
        }
    }

    fn partial(&self, content: Vec<AssistantBlock>) -> AssistantMessage {
        AssistantMessage {
            content,
            api: self.model.api.clone(),
            provider: self.model.provider.clone(),
            model: self.model.id.clone(),
            usage: self.usage,
            stop_reason: self.stop_reason,
            timestamp: (self.now)(),
        }
    }
}
