use std::collections::HashMap;

use crate::chunk::calculate_cost;
use crate::events::{AssistantBlock, AssistantMessage, Event};
use crate::responses::ServiceTier;
use crate::responses_event::{parse_responses_event, ResponsesEventKind};
use crate::types::{Cost, Model, StopReason, TextPart, ThinkingPart, ToolCall, Usage};

enum Part {
    Text(String),
    Thinking(String),
    Call(Option<ToolCall>),
}

pub struct ResponsesStream {
    model: Model,
    tier: Option<ServiceTier>,
    now: Box<dyn Fn() -> i64>,
    usage: Usage,
    stop_reason: StopReason,
    parts: Vec<Part>,
    open_text: Option<usize>,
    open_thinking: Option<usize>,
    calls: HashMap<String, (usize, ToolCall)>,
}

impl ResponsesStream {
    pub fn new(model: Model, tier: Option<ServiceTier>, now: impl Fn() -> i64 + 'static) -> Self {
        ResponsesStream {
            model,
            tier,
            now: Box::new(now),
            usage: Usage::default(),
            stop_reason: StopReason::Stop,
            parts: Vec::new(),
            open_text: None,
            open_thinking: None,
            calls: HashMap::new(),
        }
    }

    pub fn start(&self) -> Event {
        Event::Start {
            partial: self.partial(Vec::new()),
        }
    }

    pub fn push(&mut self, data: &str, out: &mut Vec<Event>) {
        let Some(event) = parse_responses_event(data) else {
            return;
        };
        match event.kind {
            ResponsesEventKind::TextDelta(delta) => {
                let content_index = self.open(false, out);
                if let Part::Text(text) = &mut self.parts[content_index] {
                    text.push_str(&delta);
                }
                out.push(Event::TextDelta {
                    content_index,
                    delta,
                    partial: self.partial(Vec::new()),
                });
            }
            ResponsesEventKind::ReasoningDelta(delta) => {
                let content_index = self.open(true, out);
                if let Part::Thinking(thinking) = &mut self.parts[content_index] {
                    thinking.push_str(&delta);
                }
                out.push(Event::ThinkingDelta {
                    content_index,
                    delta,
                    partial: self.partial(Vec::new()),
                });
            }
            ResponsesEventKind::ReasoningDone => self.close(true, out),
            ResponsesEventKind::OutputItemAdded(item) if item.item_type == "function_call" => {
                self.close(true, out);
                self.close(false, out);
                let content_index = self.parts.len();
                self.parts.push(Part::Call(None));
                let item_id = item.id.unwrap_or_default();
                let call = ToolCall {
                    id: format!("{}|{}", item.call_id.unwrap_or_default(), item_id),
                    name: item.name.unwrap_or_default(),
                    ..ToolCall::default()
                };
                out.push(Event::ToolCallStart {
                    content_index,
                    id: call.id.clone(),
                    name: call.name.clone(),
                    partial: self.partial(Vec::new()),
                });
                self.calls.insert(item_id, (content_index, call));
            }
            ResponsesEventKind::FunctionCallArgumentsDelta { item_id, delta } => {
                let Some((content_index, call)) = self.calls.get_mut(&item_id) else {
                    return;
                };
                call.arguments.push_str(&delta);
                let content_index = *content_index;
                out.push(Event::ToolCallDelta {
                    content_index,
                    delta,
                    partial: self.partial(Vec::new()),
                });
            }
            ResponsesEventKind::OutputItemDone(item) if item.item_type == "message" => {
                self.close(false, out)
            }
            ResponsesEventKind::OutputItemDone(item) if item.item_type == "function_call" => {
                let item_id = item.id.unwrap_or_default();
                let Some((content_index, call)) = self.calls.remove(&item_id) else {
                    return;
                };
                self.parts[content_index] = Part::Call(Some(call.clone()));
                out.push(Event::ToolCallEnd {
                    content_index,
                    tool_call: call,
                    partial: self.partial(Vec::new()),
                });
            }
            ResponsesEventKind::Completed { status, usage } => {
                if status.as_deref() == Some("incomplete") {
                    self.stop_reason = StopReason::Length;
                }
                if let Some(usage) = usage {
                    self.usage = usage;
                }
            }
            _ => {}
        }
    }

    pub fn finish(mut self, out: &mut Vec<Event>) {
        self.close(true, out);
        self.close(false, out);
        let called = self
            .parts
            .iter()
            .any(|part| matches!(part, Part::Call(Some(_))));
        if called && self.stop_reason == StopReason::Stop {
            self.stop_reason = StopReason::ToolUse;
        }
        if self.usage.total_tokens == 0 {
            self.usage.total_tokens = self.usage.input_tokens + self.usage.output_tokens;
        }
        let scale = match self.tier {
            Some(ServiceTier::Flex) => 0.5,
            Some(ServiceTier::Priority) => 2.0,
            Some(ServiceTier::Default) | None => 1.0,
        };
        let cost = calculate_cost(&self.usage, &self.model.cost);
        self.usage.cost = Cost {
            input: cost.input * scale,
            output: cost.output * scale,
            cache_read: cost.cache_read * scale,
            cache_write: cost.cache_write * scale,
            total: cost.total * scale,
        };
        let mut content: Vec<AssistantBlock> = std::mem::take(&mut self.parts)
            .into_iter()
            .filter_map(|part| match part {
                Part::Text(text) => Some(AssistantBlock::Text(TextPart { text })),
                Part::Thinking(thinking) => Some(AssistantBlock::Thinking(ThinkingPart {
                    thinking,
                    signature: String::new(),
                })),
                Part::Call(call) => call.map(AssistantBlock::ToolCall),
            })
            .collect();
        if content.is_empty() {
            content.push(AssistantBlock::Text(TextPart::default()));
        }
        out.push(Event::Done {
            message: self.partial(content),
        });
    }

    fn slot(&mut self, thinking: bool) -> &mut Option<usize> {
        match thinking {
            true => &mut self.open_thinking,
            false => &mut self.open_text,
        }
    }

    fn open(&mut self, thinking: bool, out: &mut Vec<Event>) -> usize {
        if let Some(content_index) = *self.slot(thinking) {
            return content_index;
        }
        self.close(!thinking, out);
        let content_index = self.parts.len();
        *self.slot(thinking) = Some(content_index);
        let partial = self.partial(Vec::new());
        out.push(match thinking {
            true => Event::ThinkingStart {
                content_index,
                partial,
            },
            false => Event::TextStart {
                content_index,
                partial,
            },
        });
        self.parts.push(match thinking {
            true => Part::Thinking(String::new()),
            false => Part::Text(String::new()),
        });
        content_index
    }

    fn close(&mut self, thinking: bool, out: &mut Vec<Event>) {
        let Some(content_index) = self.slot(thinking).take() else {
            return;
        };
        let partial = self.partial(Vec::new());
        out.push(match &self.parts[content_index] {
            Part::Thinking(thinking) => Event::ThinkingEnd {
                content_index,
                thinking: thinking.clone(),
                partial,
            },
            Part::Text(text) => Event::TextEnd {
                content_index,
                text: text.clone(),
                partial,
            },
            Part::Call(_) => return,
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
}
