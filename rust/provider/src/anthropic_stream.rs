use std::collections::HashMap;

use crate::anthropic_event::{
    anthropic_empty_response_reason, parse_anthropic_event, AnthropicBlockType, AnthropicDelta,
    AnthropicEvent,
};
use crate::chunk::calculate_cost;
use crate::events::{AssistantBlock, AssistantMessage, Event};
use crate::types::{Model, StopReason, TextPart, ThinkingPart, ToolCall, Usage};

pub(crate) enum AnthropicFailure {
    Api(String),
    Empty(String),
}

impl AnthropicFailure {
    pub(crate) fn into_event(self) -> Event {
        let reason = match self {
            Self::Api(reason) | Self::Empty(reason) => reason,
        };
        Event::Error { reason }
    }
}

pub struct AnthropicStream {
    model: Model,
    now: Box<dyn Fn() -> i64>,
    usage: Usage,
    stop_reason: StopReason,
    blocks: HashMap<i64, (AnthropicBlockType, usize)>,
    completed: Vec<AssistantBlock>,
    text: String,
    thinking: String,
    signature: String,
    calls: HashMap<i64, ToolCall>,
}

impl AnthropicStream {
    pub fn new(model: Model, now: impl Fn() -> i64 + 'static) -> Self {
        AnthropicStream {
            model,
            now: Box::new(now),
            usage: Usage::default(),
            stop_reason: StopReason::Stop,
            blocks: HashMap::new(),
            completed: Vec::new(),
            text: String::new(),
            thinking: String::new(),
            signature: String::new(),
            calls: HashMap::new(),
        }
    }

    pub fn start(&self) -> Event {
        Event::Start {
            partial: self.partial(Vec::new()),
        }
    }

    pub fn push(&mut self, data: &str, out: &mut Vec<Event>) -> bool {
        match self.apply(parse_anthropic_event(data), out) {
            Ok(()) => true,
            Err(failure) => {
                out.push(failure.into_event());
                false
            }
        }
    }

    pub(crate) fn apply(
        &mut self,
        event: Option<AnthropicEvent>,
        out: &mut Vec<Event>,
    ) -> Result<(), AnthropicFailure> {
        match event {
            Some(AnthropicEvent::ApiError(reason)) => return Err(AnthropicFailure::Api(reason)),
            Some(AnthropicEvent::MessageStart(usage)) => {
                self.usage.input_tokens = usage.input_tokens;
                self.usage.output_tokens = usage.output_tokens;
                self.usage.cache_read_tokens = usage.cache_read_tokens;
                self.usage.cache_write_tokens = usage.cache_write_tokens;
            }
            Some(AnthropicEvent::BlockStart {
                index,
                block,
                id,
                name,
            }) => self.begin(index, block, id, name, out),
            Some(AnthropicEvent::BlockDelta {
                index,
                delta: Some(delta),
            }) => self.extend(index, delta, out),
            Some(AnthropicEvent::BlockStop(index)) => self.end(index, out),
            Some(AnthropicEvent::MessageDelta {
                stop,
                output_tokens,
            }) => {
                self.stop_reason = stop;
                self.usage.output_tokens = output_tokens;
                self.usage.cost = calculate_cost(&self.usage, &self.model.cost);
            }
            Some(AnthropicEvent::BlockDelta { delta: None, .. })
            | Some(AnthropicEvent::MessageStop)
            | None => {}
        }
        Ok(())
    }

    pub fn finish(self, raw_body: &str, out: &mut Vec<Event>) {
        out.push(match self.finish_message(raw_body) {
            Ok(message) => Event::Done { message },
            Err(failure) => failure.into_event(),
        });
    }

    pub(crate) fn finish_message(
        mut self,
        raw_body: &str,
    ) -> Result<AssistantMessage, AnthropicFailure> {
        if self.usage.total_tokens == 0 {
            self.usage.total_tokens = self.usage.input_tokens
                + self.usage.cache_read_tokens
                + self.usage.cache_write_tokens
                + self.usage.output_tokens;
        }
        self.usage.cost = calculate_cost(&self.usage, &self.model.cost);
        if self.completed.is_empty() && !self.text.is_empty() {
            let text = std::mem::take(&mut self.text);
            self.completed.push(AssistantBlock::Text(TextPart { text }));
        }
        if self.completed.is_empty() {
            return Err(AnthropicFailure::Empty(anthropic_empty_response_reason(
                raw_body,
            )));
        }
        let content = std::mem::take(&mut self.completed);
        Ok(self.partial(content))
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

    fn begin(
        &mut self,
        index: i64,
        block: AnthropicBlockType,
        id: String,
        name: String,
        out: &mut Vec<Event>,
    ) {
        let content_index = self.completed.len();
        let partial = self.partial(Vec::new());
        out.push(match block {
            AnthropicBlockType::Text => {
                self.text.clear();
                Event::TextStart {
                    content_index,
                    partial,
                }
            }
            AnthropicBlockType::Thinking => {
                self.thinking.clear();
                self.signature.clear();
                Event::ThinkingStart {
                    content_index,
                    partial,
                }
            }
            AnthropicBlockType::ToolUse => {
                self.calls.insert(
                    index,
                    ToolCall {
                        id: id.clone(),
                        name: name.clone(),
                        ..ToolCall::default()
                    },
                );
                Event::ToolCallStart {
                    content_index,
                    id,
                    name,
                    partial,
                }
            }
        });
        self.blocks.insert(index, (block, content_index));
    }

    fn extend(&mut self, index: i64, delta: AnthropicDelta, out: &mut Vec<Event>) {
        let Some(&(_, content_index)) = self.blocks.get(&index) else {
            return;
        };
        let event = match delta {
            AnthropicDelta::Text(text) => {
                self.text.push_str(&text);
                Event::TextDelta {
                    content_index,
                    delta: text,
                    partial: self.partial(Vec::new()),
                }
            }
            AnthropicDelta::Thinking(text) => {
                self.thinking.push_str(&text);
                Event::ThinkingDelta {
                    content_index,
                    delta: text,
                    partial: self.partial(Vec::new()),
                }
            }
            AnthropicDelta::Signature(text) => {
                self.signature.push_str(&text);
                return;
            }
            AnthropicDelta::InputJson(text) => {
                let Some(call) = self.calls.get_mut(&index) else {
                    return;
                };
                call.arguments.push_str(&text);
                Event::ToolCallDelta {
                    content_index,
                    delta: text,
                    partial: self.partial(Vec::new()),
                }
            }
        };
        out.push(event);
    }

    fn end(&mut self, index: i64, out: &mut Vec<Event>) {
        let Some(&(block, content_index)) = self.blocks.get(&index) else {
            return;
        };
        let event = match block {
            AnthropicBlockType::Text => {
                self.completed.push(AssistantBlock::Text(TextPart {
                    text: self.text.clone(),
                }));
                Event::TextEnd {
                    content_index,
                    text: self.text.clone(),
                    partial: self.partial(Vec::new()),
                }
            }
            AnthropicBlockType::Thinking => {
                self.completed.push(AssistantBlock::Thinking(ThinkingPart {
                    thinking: self.thinking.clone(),
                    signature: self.signature.clone(),
                }));
                Event::ThinkingEnd {
                    content_index,
                    thinking: self.thinking.clone(),
                    partial: self.partial(self.completed.clone()),
                }
            }
            AnthropicBlockType::ToolUse => {
                let Some(call) = self.calls.get(&index).cloned() else {
                    return;
                };
                self.completed.push(AssistantBlock::ToolCall(call.clone()));
                Event::ToolCallEnd {
                    content_index: self.completed.len() - 1,
                    tool_call: call,
                    partial: self.partial(Vec::new()),
                }
            }
        };
        out.push(event);
    }
}
