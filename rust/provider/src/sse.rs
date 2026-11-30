use std::fmt;

pub const DEFAULT_LINE_LIMIT: usize = 1024 * 1024;
pub const DEFAULT_EVENT_LIMIT: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SseError {
    LineTooLarge,
    EventTooLarge,
}

impl fmt::Display for SseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SseError::LineTooLarge => "sse line too large",
            SseError::EventTooLarge => "sse event too large",
        })
    }
}

impl std::error::Error for SseError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SseEvent {
    pub event_type: Option<String>,
    pub data: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SseLimits {
    pub line_bytes: usize,
    pub event_bytes: usize,
}

impl Default for SseLimits {
    fn default() -> Self {
        SseLimits {
            line_bytes: DEFAULT_LINE_LIMIT,
            event_bytes: DEFAULT_EVENT_LIMIT,
        }
    }
}

#[derive(Debug, Default)]
pub struct SseParser {
    limits: SseLimits,
    line: Vec<u8>,
    event_type: Option<Vec<u8>>,
    data: Option<Vec<u8>>,
    pending_cr: bool,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_limits(limits: SseLimits) -> Self {
        let defaults = SseLimits::default();
        let pick = |value: usize, default: usize| if value == 0 { default } else { value };
        SseParser {
            limits: SseLimits {
                line_bytes: pick(limits.line_bytes, defaults.line_bytes),
                event_bytes: pick(limits.event_bytes, defaults.event_bytes),
            },
            ..Self::default()
        }
    }

    pub fn limits(&self) -> SseLimits {
        self.limits
    }

    pub fn feed(&mut self, chunk: &[u8]) -> Result<Vec<SseEvent>, SseError> {
        let mut events = Vec::new();
        for &byte in chunk {
            if std::mem::take(&mut self.pending_cr) && byte == b'\n' {
                continue;
            }
            match byte {
                b'\n' => self.finish_line(&mut events)?,
                b'\r' => {
                    self.finish_line(&mut events)?;
                    self.pending_cr = true;
                }
                _ => {
                    if self.line.len() >= self.limits.line_bytes {
                        return Err(SseError::LineTooLarge);
                    }
                    self.line.push(byte);
                }
            }
        }
        Ok(events)
    }

    pub fn reset(&mut self) {
        self.line.clear();
        self.pending_cr = false;
        self.event_type = None;
        self.data = None;
    }

    fn finish_line(&mut self, events: &mut Vec<SseEvent>) -> Result<(), SseError> {
        if self.line.is_empty() {
            if let Some(data) = self.data.take() {
                events.push(SseEvent {
                    event_type: self.event_type.take().map(lossy),
                    data: lossy(data),
                });
            }
            return Ok(());
        }
        let line = std::mem::take(&mut self.line);
        let result = self.process_line(&line);
        self.line = line;
        if result.is_ok() {
            self.line.clear();
        }
        result
    }

    fn process_line(&mut self, line: &[u8]) -> Result<(), SseError> {
        if line[0] == b':' {
            return Ok(());
        }
        let (field, mut value) = match line.iter().position(|&b| b == b':') {
            Some(at) => (&line[..at], &line[at + 1..]),
            None => (line, &[][..]),
        };
        if value.first() == Some(&b' ') {
            value = &value[1..];
        }
        match field {
            b"event" => self.set_event_type(value),
            b"data" => self.append_data(value),
            _ => Ok(()),
        }
    }

    fn set_event_type(&mut self, value: &[u8]) -> Result<(), SseError> {
        let data_len = self.data.as_ref().map_or(0, Vec::len);
        if value.len() > self.limits.event_bytes.saturating_sub(data_len) {
            return Err(SseError::EventTooLarge);
        }
        self.event_type = Some(value.to_vec());
        Ok(())
    }

    fn append_data(&mut self, value: &[u8]) -> Result<(), SseError> {
        let type_len = self.event_type.as_ref().map_or(0, Vec::len);
        let data_len = self.data.as_ref().map_or(0, Vec::len);
        let separator = usize::from(self.data.is_some());
        let remaining = self
            .limits
            .event_bytes
            .saturating_sub(type_len)
            .saturating_sub(data_len);
        if separator > remaining || value.len() > remaining - separator {
            return Err(SseError::EventTooLarge);
        }
        let data = self.data.get_or_insert_with(Vec::new);
        if separator != 0 {
            data.push(b'\n');
        }
        data.extend_from_slice(value);
        Ok(())
    }
}

fn lossy(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes)
        .unwrap_or_else(|err| String::from_utf8_lossy(err.as_bytes()).into_owned())
}
