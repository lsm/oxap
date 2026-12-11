use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{bounded, SendError, SendTimeoutError, Sender};

use oxap_adapter::{transcript_tail, NativeTurn, TranscriptItem};
use oxap_agent::{compacted_history, Compaction, Event, Termination, INPUT_DROPPED};
use oxap_provider::{
    AssistantContent, ContentPart, ImagePart, Message, Model, StopReason, TextPart, ThinkingPart,
    ToolCall, ToolResult, UserContent,
};
use serde_json::{json, Value};

use crate::replay::Replay;

type Fields = Vec<(&'static str, Value)>;

const FLUSH_WAIT: Duration = Duration::from_secs(2);
const PAYLOAD_BUDGET: usize = 4 * 1024 * 1024;
const UNBUDGETED: [&str; 5] = ["type", "role", "stop_reason", "outcome", "reason"];

type Queued = Box<dyn FnOnce() + Send>;

#[derive(Clone)]
pub(crate) struct Store {
    pub(crate) dir: PathBuf,
    writes: Sender<Queued>,
    pending: Arc<AtomicUsize>,
}

impl Store {
    pub(crate) fn new(dir: PathBuf) -> Self {
        let (writes, queued) = bounded::<Queued>(256);
        let writer = thread::Builder::new().name("oxap-session-store".into());
        let _written_inline_without_one =
            writer.spawn(move || queued.iter().for_each(|write| write()));
        let pending = Arc::default();
        Self {
            dir,
            writes,
            pending,
        }
    }

    pub(crate) fn write(&self, write: impl FnOnce() + Send + 'static) {
        let pending = Arc::clone(&self.pending);
        pending.fetch_add(1, Ordering::SeqCst);
        let counted = move || {
            write();
            pending.fetch_sub(1, Ordering::SeqCst);
        };
        if let Err(SendError(write)) = self.writes.send(Box::new(counted)) {
            write();
        }
    }

    pub(crate) fn flush(&self) -> bool {
        if self.pending.load(Ordering::SeqCst) == 0 {
            return true;
        }
        let by = Instant::now() + FLUSH_WAIT;
        let (done, written) = bounded(1);
        let barrier: Queued = Box::new(move || {
            let _or_the_flusher_gave_up = done.send(());
        });
        match self.writes.send_deadline(barrier, by) {
            Ok(()) => written.recv_deadline(by).is_ok(),
            Err(SendTimeoutError::Disconnected(_)) => true,
            Err(SendTimeoutError::Timeout(_)) => false,
        }
    }
}

pub(crate) fn storable(id: &str) -> bool {
    !(id.is_empty() || id.contains(['/', '\\', '\n', '\0']) || id.contains(".."))
}

pub(crate) struct Recorder {
    dir: PathBuf,
    id: String,
    written: Option<(String, String)>,
    held: Vec<(Model, i64, Event)>,
    tail: Option<([i64; 6], String)>,
}

impl Recorder {
    pub(crate) fn new(dir: &Path, id: &str) -> Option<Self> {
        storable(id).then(|| Self {
            dir: dir.to_owned(),
            id: id.to_owned(),
            written: None,
            held: Vec::new(),
            tail: None,
        })
    }

    pub(crate) fn transcript_cursor(&mut self) -> Option<String> {
        let stamp = fs::metadata(self.path(".jsonl")).ok().map(|held| {
            let size = held.size() as i64;
            let inode = held.ino() as i64;
            [
                size,
                inode,
                held.mtime(),
                held.mtime_nsec(),
                held.ctime(),
                held.ctime_nsec(),
            ]
        });
        match (stamp, &self.tail) {
            (Some(now), Some((then, cursor))) if now == *then => return Some(cursor.clone()),
            _ => {}
        }
        let cursor = transcript_tail(&self.id, &entries(&self.dir, &self.id).ok()?);
        self.tail = stamp.map(|now| (now, cursor.clone()));
        Some(cursor)
    }

    pub(crate) fn record(
        &mut self,
        model: &Model,
        at_ms: i64,
        event: &Event,
        in_run: bool,
    ) -> io::Result<()> {
        if let Event::MessageEnd {
            message: Message::User(_),
            ..
        } = event
        {
            self.held.push((model.clone(), at_ms, event.clone()));
            return Ok(());
        }
        let mut held = Vec::new();
        if drops_input(event) {
            self.held.clear();
        } else if recorded(event) {
            held = std::mem::take(&mut self.held);
        }
        let held = held
            .iter()
            .map(|(model, at_ms, input)| (model, *at_ms, input));
        let written: Vec<_> = held
            .chain([(model, at_ms, event)])
            .map(|(model, at_ms, event)| self.write(model, at_ms, event, in_run))
            .collect();
        written.into_iter().collect()
    }

    fn write(&mut self, model: &Model, at_ms: i64, event: &Event, in_run: bool) -> io::Result<()> {
        let author = (model.id.clone(), model.provider.clone());
        let (saved, ends) = match event {
            Event::MessageEnd { message, .. } => (message_end(message, at_ms), false),
            Event::TurnEnd(reply) => (
                message_end(&Message::Assistant(reply.clone()), at_ms),
                false,
            ),
            Event::CompactionEnd(Compaction::Completed {
                history,
                transcript,
                ..
            }) => (
                compaction_end(history, transcript.as_deref(), in_run),
                false,
            ),
            Event::AgentEnd(result) => (
                agent_end(result.termination, &result.final_message.stop_reason),
                true,
            ),
            Event::RunFailed(_) => (
                vec![("type", "agent_end".into()), ("reason", "error".into())],
                true,
            ),
            _ => return Ok(()),
        };
        let budget: usize = saved
            .iter()
            .filter(|(key, _)| !UNBUDGETED.contains(key))
            .filter_map(|(_, value)| value.as_str())
            .map(|text| text.len() * 6)
            .sum();
        if budget > PAYLOAD_BUDGET {
            return Ok(());
        }
        let compacts = saved[0].1 == "compaction_end";
        let changed = compacts || self.written.as_ref() != Some(&author);
        let mut line = String::from("{");
        if changed {
            let metadata = vec![
                ("session_id", self.id.clone().into()),
                ("model", author.0.clone().into()),
                ("provider", author.1.clone().into()),
                ("last_active", at_ms.into()),
            ];
            line.push_str(&format!("\"metadata\":{},", object(&metadata)));
        }
        line.push_str(&format!("\"event\":{}}}\n", object(&saved)));
        fs::create_dir_all(&self.dir)?;
        let (held, offset) = self.append(&line, ends)?;
        let indexed = match changed || ends {
            true => self.index(&author, at_ms, compacts.then_some(offset)),
            false => Ok(()),
        };
        drop(held);
        self.written = Some(author);
        indexed
    }

    fn path(&self, suffix: &str) -> PathBuf {
        self.dir.join(format!("{}{suffix}", self.id))
    }

    fn append(&self, line: &str, settled: bool) -> io::Result<(File, u64)> {
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(self.path(".jsonl"))?;
        file.lock()?;
        let size = file.metadata()?.len();
        let written = (&file).write_all(line.as_bytes());
        if let Err(failed) = written {
            let _left_as_it_was_or_not = file.set_len(size);
            return Err(failed);
        }
        if settled {
            file.sync_all()?;
        }
        Ok((file, size))
    }

    fn index(
        &self,
        author: &(String, String),
        at_ms: i64,
        compaction: Option<u64>,
    ) -> io::Result<()> {
        let path = self.path(".meta.json");
        let mut index = match fs::read(&path) {
            Err(absent) if absent.kind() == io::ErrorKind::NotFound => serde_json::from_value(
                json!({"session_id": self.id, "created_at": at_ms, "compaction_offset": 0, "compactions": 0, "title": "", "title_generated": false, "title_renamed": false}),
            )?,
            read => match serde_json::from_slice(&read?)? {
                Value::Object(fields) => fields,
                _ => return Err(io::ErrorKind::InvalidData.into()),
            },
        };
        index.insert("model".into(), author.0.clone().into());
        index.insert("provider".into(), author.1.clone().into());
        index.insert("last_active".into(), at_ms.into());
        if let Some(offset) = compaction {
            index.insert("compaction_offset".into(), offset.into());
        }
        let staged = self.path(&format!(".meta.json.{}.tmp", std::process::id()));
        let _absent_unless_a_write_was_cut_off = fs::remove_file(&staged);
        let written = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&staged)
            .and_then(|mut file| {
                file.write_all(Value::Object(index).to_string().as_bytes())?;
                file.sync_all()
            })
            .and_then(|()| fs::rename(&staged, path));
        if written.is_err() {
            let _gone_or_never_made = fs::remove_file(&staged);
        }
        written
    }
}

fn drops_input(event: &Event) -> bool {
    matches!(event, Event::TurnEnd(reply) if not_kept(reply))
}

pub(crate) fn not_kept(reply: &AssistantContent) -> bool {
    let noted = format!(" ({INPUT_DROPPED})");
    let text = reply.parts.iter().find_map(|part| match part {
        ContentPart::Text(text) => Some(&text.text),
        _ => None,
    });
    reply.stop_reason == StopReason::Error && text.is_some_and(|text| text.ends_with(&noted))
}

pub(crate) fn written(event: &Event) -> Option<bool> {
    match event {
        Event::MessageEnd { message, .. } => Some(matches!(message, Message::User(_))),
        Event::TurnEnd(_)
        | Event::CompactionEnd(Compaction::Completed { .. })
        | Event::AgentEnd(_)
        | Event::RunFailed(_) => Some(false),
        _ => None,
    }
}

pub(crate) fn recorded(event: &Event) -> bool {
    matches!(
        event,
        Event::TextDelta(_)
            | Event::ReasoningDelta(_)
            | Event::ToolCallGated(_)
            | Event::ToolCallRequested(_)
            | Event::MessageEnd { .. }
            | Event::TurnEnd(_)
            | Event::CompactionEnd(Compaction::Completed { .. })
            | Event::AgentEnd(_)
            | Event::RunFailed(_)
    )
}

fn message_end(message: &Message, at_ms: i64) -> Fields {
    let (mut tool_call_id, mut tool_name, mut tool_calls, mut details, mut artifacts) =
        Default::default();
    let (mut stop_reason, mut is_error) = ("stop", false);
    let (role, parts) = match message {
        Message::User(UserContent::Text(text)) => (
            "user",
            vec![ContentPart::Text(oxap_provider::TextPart {
                text: text.clone(),
            })],
        ),
        Message::User(UserContent::Parts(parts)) => ("user", parts.clone()),
        Message::Assistant(reply) => {
            let calls = reply
                .parts
                .iter()
                .filter(|part| matches!(part, ContentPart::ToolCall(_)));
            tool_calls = Value::Array(calls.map(part).collect()).to_string();
            stop_reason = reply.stop_reason.as_str();
            ("assistant", reply.parts.clone())
        }
        Message::ToolResult(result) => {
            tool_call_id = result.tool_call_id.clone();
            tool_name = result.tool_name.clone();
            details = result
                .details
                .as_ref()
                .map(Value::to_string)
                .unwrap_or_default();
            artifacts = json!(result.artifacts).to_string();
            is_error = result.is_error;
            ("tool_result", result.parts.clone())
        }
    };
    let text = parts.iter().find_map(|part| match part {
        ContentPart::Text(text) => Some(text.text.clone()),
        _ => None,
    });
    let content = Value::Array(parts.iter().map(part).collect()).to_string();
    vec![
        ("type", "message_end".into()),
        ("role", role.into()),
        ("text", text.unwrap_or_default().into()),
        ("content_json", content.into()),
        ("tool_call_id", tool_call_id.into()),
        ("tool_name", tool_name.into()),
        ("args_json", "".into()),
        ("tool_calls_json", tool_calls.into()),
        ("details_json", details.into()),
        ("artifacts_json", artifacts.into()),
        ("stop_reason", stop_reason.into()),
        ("is_error", is_error.into()),
        ("at_ms", at_ms.into()),
    ]
}

fn object(fields: &Fields) -> String {
    let members: Vec<String> = fields
        .iter()
        .map(|(key, value)| format!("{}:{value}", Value::from(*key)))
        .collect();
    format!("{{{}}}", members.join(","))
}

fn part(part: &ContentPart) -> Value {
    match part {
        ContentPart::Text(text) => json!({"type": "text", "text": text.text}),
        ContentPart::Image(image) => {
            json!({"type": "image", "data": image.data, "mime_type": image.media_type})
        }
        ContentPart::Thinking(thinking) if thinking.signature.is_empty() => {
            json!({"type": "thinking", "thinking": thinking.thinking})
        }
        ContentPart::Thinking(thinking) => {
            json!({"type": "thinking", "thinking": thinking.thinking, "thinking_signature": thinking.signature})
        }
        ContentPart::ToolCall(call) => {
            let mut saved = json!({"type": "tool_call", "id": call.id, "name": call.name, "arguments_json": call.arguments});
            if let Some(signature) = &call.thought_signature {
                saved["thought_signature"] = signature.clone().into();
            }
            saved
        }
    }
}

fn compaction_end(history: &[Message], transcript: Option<&str>, in_run: bool) -> Fields {
    let text = match history.first() {
        Some(Message::User(UserContent::Text(text))) => text.as_str(),
        _ => "",
    };
    let mut saved = vec![
        ("type", "compaction_end".into()),
        ("outcome", "completed".into()),
    ];
    if in_run {
        saved.push(("in_run", true.into()));
    }
    saved.push(("text", text.into()));
    saved.push(("transcript", transcript.unwrap_or_default().into()));
    saved.push(("message", "".into()));
    saved
}

fn agent_end(termination: Termination, stop_reason: &StopReason) -> Fields {
    let reason = match (termination, stop_reason) {
        (Termination::Cancelled, _) => "cancelled",
        (_, StopReason::Error) => "error",
        _ => "completed",
    };
    vec![("type", "agent_end".into()), ("reason", reason.into())]
}

fn records(dir: &Path, id: &str) -> io::Result<Option<Vec<(u64, Value)>>> {
    let Some(recorder) = Recorder::new(dir, id) else {
        return Ok(None);
    };
    let bytes = match fs::read(recorder.path(".jsonl")) {
        Err(absent) if absent.kind() == io::ErrorKind::NotFound => return Ok(None),
        read => read?,
    };
    let mut offset = 0;
    let mut parsed = Vec::new();
    for line in bytes.split_inclusive(|byte| *byte == b'\n') {
        parsed.extend(
            serde_json::from_slice(line)
                .ok()
                .map(|record| (offset, record)),
        );
        offset += line.len() as u64;
    }
    Ok(Some(parsed))
}

fn replayed(dir: &Path, id: &str) -> io::Result<Replay> {
    let mut replay = Replay::default();
    for (offset, record) in records(dir, id)?.unwrap_or_default() {
        replay.apply(offset, &record);
    }
    Ok(replay)
}

pub(crate) fn entries(dir: &Path, id: &str) -> io::Result<Vec<TranscriptItem>> {
    Ok(replayed(dir, id)?.items)
}

pub(crate) fn begin(dir: &Path, id: &str, model: &Model, at_ms: i64) -> io::Result<()> {
    let Some(recorder) = Recorder::new(dir, id) else {
        return Ok(());
    };
    if recorder.path(".meta.json").exists() {
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(recorder.path(".jsonl"))?;
    recorder.index(&(model.id.clone(), model.provider.clone()), at_ms, None)
}

pub(crate) fn conversation(dir: &Path, id: &str) -> bool {
    matches!(load(dir, id), Ok(Some(history)) if !history.is_empty())
}

pub(crate) fn load(dir: &Path, id: &str) -> io::Result<Option<Vec<Message>>> {
    let Some(records) = records(dir, id)? else {
        return Ok(None);
    };
    let mut author = Model::default();
    let mut history = Vec::new();
    for (_, record) in &records {
        let said = |key: &str| record["metadata"][key].as_str().map(str::to_owned);
        author.id = said("model").unwrap_or(author.id);
        author.provider = said("provider").unwrap_or(author.provider);
        let event = &record["event"];
        let field = |key: &str| event[key].as_str().unwrap_or_default();
        match (field("type"), field("outcome"), field("text")) {
            ("message_end", ..) => history.extend(saved_message(event, &author)?),
            ("compaction_end", "completed", text) if !text.is_empty() => {
                history = compacted_history(text.to_owned(), &author);
            }
            _ => {}
        }
    }
    Ok(Some(history))
}

pub(crate) fn turns(dir: &Path, id: &str, max_turns: usize) -> Vec<NativeTurn> {
    let Ok(replay) = replayed(dir, id) else {
        return Vec::new();
    };
    let turn = |role: &str, text: &str, at_ms: i64| NativeTurn {
        role: role.into(),
        text: text.into(),
        at_ms,
    };
    let mut found = Vec::new();
    let mut reply = None;
    for (at_ms, message) in replay.messages {
        match message {
            Message::User(content) => {
                let text = match &content {
                    UserContent::Text(text) => text.as_str(),
                    UserContent::Parts(parts) => parts.iter().find_map(text_of).unwrap_or_default(),
                };
                let text = text.trim_matches([' ', '\t', '\r', '\n']);
                if !text.is_empty() {
                    found.extend(reply.take());
                    found.push(turn("user", text, at_ms));
                }
            }
            Message::Assistant(said) => {
                let text: String = said.parts.iter().filter_map(text_of).collect();
                if !text.is_empty() {
                    reply = Some(turn("assistant", &text, at_ms));
                }
            }
            Message::ToolResult(_) => {}
        }
    }
    found.extend(reply);
    found.truncate(max_turns);
    found
}

fn text_of(part: &ContentPart) -> Option<&str> {
    match part {
        ContentPart::Text(text) => Some(&text.text),
        _ => None,
    }
}

pub(crate) fn saved_message(event: &Value, author: &Model) -> io::Result<Option<Message>> {
    let field = |key: &str| event[key].as_str().unwrap_or_default();
    let parts = match field("content_json") {
        "" => None,
        content => Some(saved_parts(content)?),
    };
    Ok(match (field("role"), parts) {
        ("user", Some(parts)) => Some(Message::User(match &parts[..] {
            [ContentPart::Text(text)] => UserContent::Text(text.text.clone()),
            _ => UserContent::Parts(parts),
        })),
        ("user", None) if !field("text").is_empty() => {
            Some(Message::User(UserContent::Text(field("text").into())))
        }
        ("assistant", Some(parts)) => {
            let calls = parts
                .iter()
                .any(|part| matches!(part, ContentPart::ToolCall(_)));
            let stop_reason = match (field("stop_reason"), calls) {
                ("stop", true) => StopReason::ToolUse,
                (named, _) => stop_reason(named),
            };
            Some(Message::Assistant(AssistantContent {
                parts,
                stop_reason,
                api: String::new(),
                provider: author.provider.clone(),
                model: author.id.clone(),
            }))
        }
        ("tool_result", Some(parts)) if !field("tool_call_id").is_empty() => {
            Some(Message::ToolResult(ToolResult {
                tool_call_id: field("tool_call_id").into(),
                tool_name: field("tool_name").into(),
                parts,
                is_error: event["is_error"].as_bool().unwrap_or_default(),
                details: serde_json::from_str(field("details_json")).ok(),
                artifacts: serde_json::from_str(field("artifacts_json")).unwrap_or_default(),
            }))
        }
        _ => None,
    })
}

pub(crate) fn saved_parts(content: &str) -> io::Result<Vec<ContentPart>> {
    let parts: Vec<Value> = serde_json::from_str(content)?;
    let text = |part: &Value, key: &str| part[key].as_str().unwrap_or_default().to_owned();
    let read = parts.iter().map(|part| match part["type"].as_str() {
        Some("text") => Ok(ContentPart::Text(TextPart {
            text: text(part, "text"),
        })),
        Some("image") => Ok(ContentPart::Image(ImagePart {
            data: text(part, "data"),
            media_type: text(part, "mime_type"),
        })),
        Some("thinking") => Ok(ContentPart::Thinking(ThinkingPart {
            thinking: text(part, "thinking"),
            signature: text(part, "thinking_signature"),
        })),
        Some("tool_call") => Ok(ContentPart::ToolCall(ToolCall {
            id: text(part, "id"),
            name: text(part, "name"),
            arguments: text(part, "arguments_json"),
            thought_signature: part["thought_signature"].as_str().map(str::to_owned),
        })),
        _ => Err(io::Error::from(io::ErrorKind::InvalidData)),
    });
    read.collect()
}

fn stop_reason(named: &str) -> StopReason {
    match named {
        "length" => StopReason::Length,
        "tool_use" => StopReason::ToolUse,
        "content_filter" => StopReason::ContentFilter,
        "aborted" => StopReason::Aborted,
        "error" => StopReason::Error,
        _ => StopReason::Stop,
    }
}
