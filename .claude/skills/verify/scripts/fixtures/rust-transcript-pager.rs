use oxap_adapter::{transcript_page, TranscriptItem, TranscriptRequest};
use oxap_protocol::{Message, MessageContent, MessageRole, TRANSCRIPT_PAGE_BYTES};

fn user(offset: u64, text: &str) -> TranscriptItem {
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

fn main() {
    let mut huge = "y".repeat(TRANSCRIPT_PAGE_BYTES + 2).into_bytes();
    huge[TRANSCRIPT_PAGE_BYTES / 2 - 1..][..2].copy_from_slice("é".as_bytes());
    let huge = String::from_utf8(huge).unwrap();
    let kept = TranscriptItem {
        offset: 80,
        compaction: "kept".into(),
        ..TranscriptItem::default()
    };
    let items = vec![
        user(0, "one"),
        user(40, "two"),
        kept,
        user(80, "same line"),
        user(120, &huge),
    ];
    let mut cursor = String::new();
    for _ in 0..4 {
        let request = TranscriptRequest {
            native_id: "s1".into(),
            limit: 2,
            cursor: cursor.clone(),
            ..TranscriptRequest::default()
        };
        let page = transcript_page(&request, &items).unwrap();
        println!("{}", serde_json::to_string(&page).unwrap());
        cursor = page.next_cursor;
    }
    let request = TranscriptRequest {
        native_id: "s1".into(),
        limit: 2,
        cursor,
        ..TranscriptRequest::default()
    };
    println!(
        "{}",
        serde_json::to_string(&transcript_page(&request, &items[4..]).unwrap()).unwrap()
    );
}
