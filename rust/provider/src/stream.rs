use std::collections::HashMap;

use crate::chunk::{calculate_cost, parse_chunk, ReasoningDetail, ToolCallDelta};
use crate::events::{AssistantBlock, AssistantMessage, Event};
use crate::types::{Model, StopReason, TextPart, ThinkingPart, ToolCall, Usage};

pub const LATE_ARGUMENTS_REASON: &str =
    "the provider streamed arguments for a tool call after its part ended";

#[derive(Clone, Copy, PartialEq, Eq)]
enum PartKind {
    Text,
    Thinking,
    ToolCall,
}

struct Part {
    kind: PartKind,
    start: usize,
    end: usize,
    api_index: i64,
}

pub struct OpenAiStream {
    model: Model,
    now: Box<dyn Fn() -> i64>,
    usage: Usage,
    stop_reason: StopReason,
    thinking: String,
    text: String,
    signature: Option<String>,
    parts: Vec<Part>,
    open: bool,
    calls: HashMap<i64, ToolCall>,
    prev_text: usize,
    prev_thinking: usize,
}

impl OpenAiStream {
    pub fn new(model: Model, now: impl Fn() -> i64 + 'static) -> Self {
        OpenAiStream {
            model,
            now: Box::new(now),
            usage: Usage::default(),
            stop_reason: StopReason::Stop,
            thinking: String::new(),
            text: String::new(),
            signature: None,
            parts: Vec::new(),
            open: false,
            calls: HashMap::new(),
            prev_text: 0,
            prev_thinking: 0,
        }
    }

    pub fn start(&self) -> Event {
        Event::Start {
            partial: self.partial(Vec::new()),
        }
    }

    pub fn push(&mut self, data: &str, out: &mut Vec<Event>) -> bool {
        let chunk = parse_chunk(data, &self.usage);
        if let Some(reason) = chunk.error {
            out.push(Event::Error { reason });
            return false;
        }
        if let Some(usage) = chunk.usage {
            self.usage = usage;
        }
        if let Some(stop) = chunk.stop_reason {
            self.stop_reason = stop;
        }
        if !chunk.signature_field.is_empty() && self.signature.is_none() {
            self.signature = Some(chunk.signature_field);
        }
        self.thinking.push_str(&chunk.thinking_delta);
        self.text.push_str(&chunk.text_delta);
        self.attach_signatures(&chunk.reasoning_details);
        if self.thinking.len() > self.prev_thinking && self.model.provider != "kimi" {
            let index = self.continue_or_begin(PartKind::Thinking, self.prev_thinking, out);
            out.push(Event::ThinkingDelta {
                content_index: index,
                delta: self.thinking[self.prev_thinking..].to_owned(),
                partial: self.partial(Vec::new()),
            });
        }
        self.prev_thinking = self.thinking.len();
        if self.text.len() > self.prev_text {
            let index = self.continue_or_begin(PartKind::Text, self.prev_text, out);
            out.push(Event::TextDelta {
                content_index: index,
                delta: self.text[self.prev_text..].to_owned(),
                partial: self.partial(Vec::new()),
            });
        }
        self.prev_text = self.text.len();
        let mut late = false;
        for call in chunk.tool_calls {
            match call {
                ToolCallDelta::Start {
                    api_index,
                    id,
                    name,
                } => {
                    if self.calls.contains_key(&api_index) {
                        continue;
                    }
                    self.close(out);
                    let index = self.begin(PartKind::ToolCall, 0, api_index);
                    self.calls.insert(
                        api_index,
                        ToolCall {
                            id: id.clone(),
                            name: name.clone(),
                            ..ToolCall::default()
                        },
                    );
                    out.push(Event::ToolCallStart {
                        content_index: index,
                        id,
                        name,
                        partial: self.partial(Vec::new()),
                    });
                }
                ToolCallDelta::Arguments {
                    api_index,
                    arguments,
                } => {
                    let open = self
                        .open_index(PartKind::ToolCall)
                        .filter(|&index| self.parts[index].api_index == api_index);
                    let (Some(index), Some(call)) = (open, self.calls.get_mut(&api_index)) else {
                        late |= self.calls.contains_key(&api_index);
                        continue;
                    };
                    call.arguments.push_str(&arguments);
                    out.push(Event::ToolCallDelta {
                        content_index: index,
                        delta: arguments,
                        partial: self.partial(Vec::new()),
                    });
                }
            }
        }
        self.attach_signatures(&chunk.reasoning_details);
        if late {
            out.push(Event::Error {
                reason: LATE_ARGUMENTS_REASON.to_owned(),
            });
        }
        !late
    }

    pub fn finish(mut self, out: &mut Vec<Event>) {
        if self.usage.total_tokens == 0 {
            self.usage.total_tokens = self.usage.input_tokens
                + self.usage.output_tokens
                + self.usage.cache_read_tokens
                + self.usage.cache_write_tokens;
        }
        self.usage.cost = calculate_cost(&self.usage, &self.model.cost);
        self.close(out);
        let start = self.covered(PartKind::Thinking);
        if self.thinking.len() > start {
            let index = self.continue_or_begin(PartKind::Thinking, start, out);
            out.push(Event::ThinkingDelta {
                content_index: index,
                delta: self.thinking[start..].to_owned(),
                partial: self.partial(Vec::new()),
            });
            self.close(out);
        }
        let mut content: Vec<AssistantBlock> =
            (0..self.parts.len()).map(|i| self.block(i)).collect();
        if content.is_empty() {
            content.push(AssistantBlock::Text(TextPart::default()));
        }
        out.push(Event::Done {
            message: self.partial(content),
        });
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

    fn attach_signatures(&mut self, details: &[ReasoningDetail]) {
        for detail in details {
            let open_id = self
                .open_index(PartKind::ToolCall)
                .and_then(|index| self.calls.get(&self.parts[index].api_index))
                .map(|call| call.id.clone());
            if open_id.as_deref() != Some(detail.tool_call_id.as_str()) {
                continue;
            }
            for call in self.calls.values_mut() {
                if call.id == detail.tool_call_id {
                    call.thought_signature = Some(detail.detail_json.clone());
                }
            }
        }
    }

    fn begin(&mut self, kind: PartKind, start: usize, api_index: i64) -> usize {
        self.parts.push(Part {
            kind,
            start,
            end: start,
            api_index,
        });
        self.open = true;
        self.parts.len() - 1
    }

    fn open_index(&self, kind: PartKind) -> Option<usize> {
        let last = self.parts.last()?;
        (self.open && last.kind == kind).then(|| self.parts.len() - 1)
    }

    fn continue_or_begin(&mut self, kind: PartKind, start: usize, out: &mut Vec<Event>) -> usize {
        if let Some(index) = self.open_index(kind) {
            return index;
        }
        self.close(out);
        let index = self.begin(kind, start, 0);
        let partial = self.partial(Vec::new());
        out.push(if kind == PartKind::Text {
            Event::TextStart {
                content_index: index,
                partial,
            }
        } else {
            Event::ThinkingStart {
                content_index: index,
                partial,
            }
        });
        index
    }

    fn covered(&self, kind: PartKind) -> usize {
        self.parts
            .iter()
            .rev()
            .find(|part| part.kind == kind)
            .map_or(0, |part| part.end)
    }

    fn block(&self, index: usize) -> AssistantBlock {
        let part = &self.parts[index];
        match part.kind {
            PartKind::Text => AssistantBlock::Text(TextPart {
                text: self.text[part.start..part.end].to_owned(),
            }),
            PartKind::Thinking => AssistantBlock::Thinking(ThinkingPart {
                thinking: self.thinking[part.start..part.end].to_owned(),
                signature: self.signature.clone().unwrap_or_default(),
            }),
            PartKind::ToolCall => AssistantBlock::ToolCall(
                self.calls.get(&part.api_index).cloned().unwrap_or_default(),
            ),
        }
    }

    fn close(&mut self, out: &mut Vec<Event>) {
        if !self.open {
            return;
        }
        self.open = false;
        let index = self.parts.len() - 1;
        let part = &mut self.parts[index];
        part.end = match part.kind {
            PartKind::Text => self.text.len(),
            PartKind::Thinking => self.thinking.len(),
            PartKind::ToolCall => 0,
        };
        let (kind, start, end, api_index) = (part.kind, part.start, part.end, part.api_index);
        let mut blocks: Vec<AssistantBlock> = (0..=index).map(|i| self.block(i)).collect();
        let event = match kind {
            PartKind::Text => Event::TextEnd {
                content_index: index,
                text: self.text[start..end].to_owned(),
                partial: self.partial(blocks),
            },
            PartKind::Thinking => Event::ThinkingEnd {
                content_index: index,
                thinking: self.thinking[start..end].to_owned(),
                partial: self.partial(blocks),
            },
            PartKind::ToolCall => {
                blocks.truncate(index);
                Event::ToolCallEnd {
                    content_index: index,
                    tool_call: self.calls.get(&api_index).cloned().unwrap_or_default(),
                    partial: self.partial(blocks),
                }
            }
        };
        out.push(event);
    }
}
