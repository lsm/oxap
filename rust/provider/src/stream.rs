use crate::chunk::{calculate_cost, parse_chunk};
use crate::events::{AssistantBlock, AssistantMessage, Event};
use crate::types::{Model, StopReason, TextPart, ThinkingPart, Usage};

#[derive(Clone, Copy, PartialEq, Eq)]
enum PartKind {
    Text,
    Thinking,
}

struct Part {
    kind: PartKind,
    start: usize,
    end: usize,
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
            prev_text: 0,
            prev_thinking: 0,
        }
    }

    pub fn start(&self) -> Event {
        Event::Start {
            partial: self.partial(Vec::new()),
        }
    }

    pub fn push(&mut self, data: &str, out: &mut Vec<Event>) {
        let chunk = parse_chunk(data, &self.usage);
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

    fn open_index(&self, kind: PartKind) -> Option<usize> {
        let last = self.parts.last()?;
        (self.open && last.kind == kind).then(|| self.parts.len() - 1)
    }

    fn continue_or_begin(&mut self, kind: PartKind, start: usize, out: &mut Vec<Event>) -> usize {
        if let Some(index) = self.open_index(kind) {
            return index;
        }
        self.close(out);
        self.parts.push(Part {
            kind,
            start,
            end: start,
        });
        self.open = true;
        let index = self.parts.len() - 1;
        let partial = self.partial(Vec::new());
        out.push(match kind {
            PartKind::Text => Event::TextStart {
                content_index: index,
                partial,
            },
            PartKind::Thinking => Event::ThinkingStart {
                content_index: index,
                partial,
            },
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
        };
        let (kind, start, end) = (part.kind, part.start, part.end);
        let blocks: Vec<AssistantBlock> = (0..=index).map(|i| self.block(i)).collect();
        let partial = self.partial(blocks);
        out.push(match kind {
            PartKind::Text => Event::TextEnd {
                content_index: index,
                text: self.text[start..end].to_owned(),
                partial,
            },
            PartKind::Thinking => Event::ThinkingEnd {
                content_index: index,
                thinking: self.thinking[start..end].to_owned(),
                partial,
            },
        });
    }
}
