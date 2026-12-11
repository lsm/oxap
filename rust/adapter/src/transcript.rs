use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use oxap_protocol::{
    Message, MessageContent, TranscriptCompactionEntry, TranscriptEntry, TranscriptEntryKind,
    TranscriptGap, TranscriptGapReason, TranscriptLoadResponse, TRANSCRIPT_PAGE_BYTES,
};
use serde_json::value::{to_raw_value, RawValue};
use serde_json::{json, Map, Value};

use crate::{Error, TranscriptRequest};

#[derive(Clone, Debug, Default)]
pub struct TranscriptItem {
    pub offset: u64,
    pub at_ms: i64,
    pub message: Option<Message>,
    pub compaction: String,
}

struct Cut {
    bound: usize,
    reduce: bool,
    keep: usize,
}

pub fn transcript_page(
    request: &TranscriptRequest,
    items: &[TranscriptItem],
) -> Result<TranscriptLoadResponse, Error> {
    let ids = entry_ids(items);
    let (mut start, mut gap) = (0, None);
    if !request.cursor.is_empty() {
        let (entry, offset) = decode(&request.native_id, &request.cursor)?;
        match ids.iter().position(|id| *id == entry) {
            _ if entry.is_empty() => {}
            Some(found) => start = found + 1,
            None => {
                let pruned = items.first().is_none_or(|item| item.offset > offset);
                let reason = match pruned {
                    true => TranscriptGapReason::PRUNED,
                    false => TranscriptGapReason::REWRITTEN,
                };
                let resumed_at = ids.first().map(|id| id.as_str().into());
                gap = Some(TranscriptGap { reason, resumed_at });
            }
        }
    }
    let mut entries = Vec::new();
    let (mut bytes, mut next) = (0, start);
    while next < items.len() && entries.len() < request.limit.max(1) {
        let (mut built, mut size) = entry(&ids[next], &items[next], None);
        if bytes + size > TRANSCRIPT_PAGE_BYTES {
            if !entries.is_empty() {
                break;
            }
            (built, size) = fit(&ids[next], &items[next]);
        }
        bytes += size;
        entries.push(built);
        next += 1;
    }
    let last = if next > start {
        Some(next - 1)
    } else {
        start.checked_sub(1)
    };
    let next_cursor = match last {
        Some(index) => encode(&request.native_id, &ids[index], items[index].offset),
        None => encode(&request.native_id, "", 0),
    };
    Ok(TranscriptLoadResponse {
        entries,
        next_cursor,
        complete: next >= items.len(),
        gap,
        ..TranscriptLoadResponse::default()
    })
}

pub fn transcript_tail(native_id: &str, items: &[TranscriptItem]) -> String {
    let ids = entry_ids(items);
    match (ids.last(), items.last()) {
        (Some(id), Some(last)) => encode(native_id, id, last.offset),
        _ => encode(native_id, "", 0),
    }
}

fn entry_ids(items: &[TranscriptItem]) -> Vec<String> {
    let ids = items.iter().enumerate().map(|(index, item)| {
        let earlier = items[..index].iter().rev();
        let repeat = earlier
            .take_while(|held| held.offset == item.offset)
            .count();
        match repeat {
            0 => format!("e{}", item.offset),
            _ => format!("e{}.{repeat}", item.offset),
        }
    });
    ids.collect()
}

fn encode(native_id: &str, entry: &str, offset: u64) -> String {
    URL_SAFE_NO_PAD.encode(format!("1\n{native_id}\n{entry}\n{offset}"))
}

fn decode(native_id: &str, cursor: &str) -> Result<(String, u64), Error> {
    let raw = URL_SAFE_NO_PAD.decode(cursor).ok();
    let raw = raw.and_then(|bytes| String::from_utf8(bytes).ok());
    let raw = raw.ok_or(Error::InvalidCursor)?;
    match raw.split('\n').collect::<Vec<_>>()[..] {
        ["1", named, entry, offset] if named == native_id => {
            let offset = offset.parse().map_err(|_| Error::InvalidCursor)?;
            Ok((entry.to_owned(), offset))
        }
        _ => Err(Error::InvalidCursor),
    }
}

fn fit(id: &str, item: &TranscriptItem) -> (TranscriptEntry, usize) {
    let parts = item.message.as_ref().and_then(|held| held.content.raw());
    let parts = parts.and_then(|raw| serde_json::from_str::<Vec<&RawValue>>(raw.get()).ok());
    let parts = parts.map_or(1, |parts| parts.len().max(1));
    let mut cut = Cut {
        bound: TRANSCRIPT_PAGE_BYTES / (parts * 2),
        reduce: false,
        keep: parts,
    };
    let mut fitted = entry(id, item, Some(&cut));
    while fitted.1 > TRANSCRIPT_PAGE_BYTES && cut.bound > 0 {
        cut.bound /= 2;
        fitted = entry(id, item, Some(&cut));
    }
    if fitted.1 > TRANSCRIPT_PAGE_BYTES {
        cut.reduce = true;
        fitted = entry(id, item, Some(&cut));
    }
    while fitted.1 > TRANSCRIPT_PAGE_BYTES && cut.keep > 1 {
        cut.keep /= 2;
        fitted = entry(id, item, Some(&cut));
    }
    fitted
}

fn entry(id: &str, item: &TranscriptItem, cut: Option<&Cut>) -> (TranscriptEntry, usize) {
    let mut entry = TranscriptEntry {
        entry_id: id.into(),
        kind: TranscriptEntryKind::MESSAGE,
        at_ms: item.at_ms.max(0),
        truncated: cut.is_some(),
        ..TranscriptEntry::default()
    };
    match (&item.message, cut) {
        (Some(message), Some(cut)) => {
            let content = cut_content(&message.content, cut);
            entry.message = Some(Message {
                content,
                ..message.clone()
            });
        }
        (Some(message), None) => entry.message = Some(message.clone()),
        (None, _) => {
            entry.kind = TranscriptEntryKind::COMPACTION;
            let summary = cut_text(&item.compaction, cut.map(|cut| cut.bound)).into();
            entry.compaction = Some(TranscriptCompactionEntry {
                summary,
                ..TranscriptCompactionEntry::default()
            });
        }
    }
    let size = serde_json::to_string(&entry).map_or(usize::MAX, |encoded| encoded.len());
    (entry, size)
}

fn cut_content(content: &MessageContent, cut: &Cut) -> MessageContent {
    let Some(raw) = content.raw() else {
        return content.clone();
    };
    if let Ok(text) = serde_json::from_str::<String>(raw.get()) {
        return MessageContent::from_text(cut_text(&text, Some(cut.bound)));
    }
    let Ok(parts) = serde_json::from_str::<Vec<Box<RawValue>>>(raw.get()) else {
        return content.clone();
    };
    let kept: Vec<_> = parts
        .into_iter()
        .take(cut.keep)
        .map(|part| cut_part(part, cut))
        .collect();
    let kept = serde_json::to_string(&kept).ok();
    kept.and_then(|kept| serde_json::from_str(&kept).ok())
        .unwrap_or_else(|| content.clone())
}

fn cut_part(part: Box<RawValue>, cut: &Cut) -> Box<RawValue> {
    let Ok(mut members) = serde_json::from_str::<Map<String, Value>>(part.get()) else {
        return part;
    };
    let kind = members
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    if kind == "image" || (cut.reduce && kind != "text" && kind != "reasoning") {
        return to_raw_value(&json!({"type": "text", "text": kind})).unwrap_or(part);
    }
    let mut changed = false;
    for key in ["text", "reasoning", "result", "arguments_json"] {
        let Some(member) = members.get_mut(key) else {
            continue;
        };
        let text = match &*member {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        let kept = cut_text(&text, Some(cut.bound));
        if kept.len() < text.len() {
            *member = Value::String(kept.to_owned());
            changed = true;
        }
    }
    match changed {
        true => to_raw_value(&members).unwrap_or(part),
        false => part,
    }
}

fn cut_text(text: &str, bound: Option<usize>) -> &str {
    let Some(mut at) = bound.filter(|bound| *bound < text.len()) else {
        return text;
    };
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    &text[..at]
}
