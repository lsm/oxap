use oxap_adapter::{transcript_page, transcript_tail, Error, TranscriptItem, TranscriptRequest};
use oxap_protocol::{
    ContentPart, ContentPartType, Message, MessageContent, MessageRole, TranscriptEntryKind,
    TranscriptGapReason, TranscriptLoadResponse, TRANSCRIPT_PAGE_BYTES,
};

fn said(offset: u64, text: &str) -> TranscriptItem {
    TranscriptItem {
        offset,
        at_ms: 1000,
        message: Some(Message {
            role: MessageRole::USER,
            content: MessageContent::from_text(text),
            ..Message::default()
        }),
        compaction: String::new(),
    }
}

fn read(cursor: &str, limit: usize, items: &[TranscriptItem]) -> TranscriptLoadResponse {
    let request = TranscriptRequest {
        native_id: "s1".into(),
        cursor: cursor.into(),
        limit,
        ..TranscriptRequest::default()
    };
    transcript_page(&request, items).unwrap()
}

fn encoded(page: &TranscriptLoadResponse) -> usize {
    serde_json::to_string(&page.entries[0]).unwrap().len()
}

fn call() -> ContentPart {
    ContentPart {
        part_type: ContentPartType::TOOL_CALL,
        tool_call_id: Some("call-identifier".into()),
        name: "a_tool_name".into(),
        arguments_json: serde_json::from_str(r#"{"n":12345678901234567890,"b":1}"#).ok(),
        ..ContentPart::default()
    }
}

fn assistant(parts: &[ContentPart]) -> TranscriptItem {
    TranscriptItem {
        message: Some(Message {
            role: MessageRole::ASSISTANT,
            content: MessageContent::from_parts(parts),
            ..Message::default()
        }),
        ..said(0, "")
    }
}

#[test]
fn a_page_holds_its_limit_and_its_cursor_reads_on_from_the_entry_after_the_last() {
    let mut items = vec![said(0, "one"), said(40, "two"), said(80, "")];
    items[2].message = None;
    items[2].compaction = "kept".into();
    let first = read("", 2, &items);
    assert_eq!(first.entries.len(), 2);
    assert!(!first.complete);
    assert_eq!(first.entries[0].entry_id.as_str(), "e0");
    assert_eq!(first.entries[0].kind, TranscriptEntryKind::MESSAGE);
    let second = read(&first.next_cursor, 100, &items);
    assert!(second.complete && second.gap.is_none());
    assert_eq!(second.entries[0].kind, TranscriptEntryKind::COMPACTION);
    assert_eq!(
        second.entries[0].compaction.as_ref().unwrap().summary,
        "kept"
    );
    let caught_up = read(&second.next_cursor, 100, &items);
    assert!(caught_up.entries.is_empty() && caught_up.complete);
    assert_eq!(caught_up.next_cursor, second.next_cursor);
    assert_eq!(transcript_tail("s1", &items), second.next_cursor);
}

#[test]
fn a_cursor_whose_entry_is_gone_resumes_at_the_oldest_entry_pruned_or_rewritten() {
    let before = read("", 2, &[said(0, "one"), said(40, "two"), said(80, "three")]);
    let pruned = read(&before.next_cursor, 100, &[said(120, "four")]);
    let gap = pruned.gap.unwrap();
    assert_eq!(gap.reason, TranscriptGapReason::PRUNED);
    assert_eq!(gap.resumed_at.unwrap().as_str(), "e120");
    let rewritten = read(
        &before.next_cursor,
        100,
        &[said(0, "one"), said(50, "two!")],
    );
    assert_eq!(
        rewritten.gap.unwrap().reason,
        TranscriptGapReason::REWRITTEN
    );
    assert_eq!(rewritten.entries.len(), 2);
    let emptied = read(&before.next_cursor, 100, &[]);
    let gap = emptied.gap.unwrap();
    assert_eq!(gap.reason, TranscriptGapReason::PRUNED);
    assert!(gap.resumed_at.is_none() && emptied.complete);
}

#[test]
fn a_cursor_that_does_not_decode_or_names_another_session_is_invalid() {
    let items = [said(0, "one"), said(40, "two")];
    let minted = read("", 1, &items).next_cursor;
    for (native_id, cursor) in [
        ("s2", minted.as_str()),
        ("s1", "not a cursor!"),
        ("s1", "Mgpz"),
    ] {
        let request = TranscriptRequest {
            native_id: native_id.into(),
            cursor: cursor.into(),
            limit: 100,
            ..TranscriptRequest::default()
        };
        assert_eq!(
            transcript_page(&request, &items).err(),
            Some(Error::InvalidCursor)
        );
    }
}

#[test]
fn an_empty_transcript_mints_a_cursor_that_reads_from_the_start_once_entries_arrive() {
    let empty = read("", 100, &[]);
    assert!(empty.complete && !empty.next_cursor.is_empty());
    let arrived = read(&empty.next_cursor, 100, &[said(0, "one")]);
    assert!(arrived.gap.is_none());
    assert_eq!(arrived.entries[0].entry_id.as_str(), "e0");
}

#[test]
fn a_page_stops_before_its_byte_bound_and_an_oversize_entry_comes_alone_cut_on_a_code_point() {
    let half = "x".repeat(TRANSCRIPT_PAGE_BYTES / 2);
    let mut huge = "y".repeat(TRANSCRIPT_PAGE_BYTES + 2).into_bytes();
    huge[TRANSCRIPT_PAGE_BYTES / 2 - 1..][..2].copy_from_slice("é".as_bytes());
    let huge = String::from_utf8(huge).unwrap();
    let items = [said(0, &half), said(1, &half), said(2, &huge)];
    let first = read("", 100, &items);
    assert_eq!(first.entries.len(), 1);
    assert!(!first.complete && !first.entries[0].truncated);
    let second = read(&first.next_cursor, 100, &items);
    let third = read(&second.next_cursor, 100, &items);
    assert_eq!((second.entries.len(), third.entries.len()), (1, 1));
    assert!(third.complete && third.entries[0].truncated);
    let text = third.entries[0]
        .message
        .as_ref()
        .unwrap()
        .content
        .text()
        .unwrap();
    assert!(text.len() < TRANSCRIPT_PAGE_BYTES && !text.ends_with('\u{fffd}'));
}

#[test]
fn an_entry_whose_text_escapes_to_several_times_its_length_is_cut_until_it_fits() {
    let page = read("", 100, &[said(0, &"\u{1}".repeat(TRANSCRIPT_PAGE_BYTES))]);
    assert!(page.entries[0].truncated && encoded(&page) <= TRANSCRIPT_PAGE_BYTES);
}

#[test]
fn an_oversize_entry_cuts_only_its_text_fields_leaving_other_parts_byte_exact() {
    let long = ContentPart {
        part_type: ContentPartType::TEXT,
        text: "z".repeat(TRANSCRIPT_PAGE_BYTES),
        ..ContentPart::default()
    };
    let mut item = assistant(&[long, call()]);
    item.at_ms = -5;
    let page = read("", 100, &[item]);
    let entry = &page.entries[0];
    assert!(entry.truncated && entry.at_ms == 0 && encoded(&page) <= TRANSCRIPT_PAGE_BYTES);
    let raw = entry.message.as_ref().unwrap().content.raw().unwrap().get();
    let parts: Vec<Box<serde_json::value::RawValue>> = serde_json::from_str(raw).unwrap();
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[1].get(), serde_json::to_string(&call()).unwrap());
}

#[test]
fn an_entry_too_large_with_every_text_emptied_reduces_its_parts_to_their_kind() {
    let first = ContentPart {
        part_type: ContentPartType::TEXT,
        text: "the first words".into(),
        ..ContentPart::default()
    };
    let parts: Vec<_> = std::iter::once(first)
        .chain(std::iter::repeat_n(call(), 40000))
        .collect();
    let page = read("", 100, &[assistant(&parts)]);
    assert!(page.entries[0].truncated && encoded(&page) <= TRANSCRIPT_PAGE_BYTES);
    let kept = page.entries[0]
        .message
        .as_ref()
        .unwrap()
        .content
        .parts()
        .unwrap();
    assert!(kept.len() >= 2 && kept.len() <= parts.len());
    assert_eq!(kept[1].part_type, ContentPartType::TEXT);
    assert_eq!(kept[1].text, "tool_call");
}
