use oxap_client::{Frame, Frames};

fn frames(document: &str) -> Vec<Frame> {
    Frames::new(document.as_bytes())
        .collect::<std::io::Result<Vec<_>>>()
        .expect("scan")
}

fn data(frames: &[Frame]) -> Vec<String> {
    frames
        .iter()
        .map(|frame| String::from_utf8(frame.data.clone()).expect("utf-8"))
        .collect()
}

#[test]
fn simple_frames_dispatch_as_message_events() {
    let got = frames("data: one\n\ndata: two\n\n");
    assert_eq!(data(&got), ["one", "two"]);
    assert!(got.iter().all(|frame| frame.event == b"message"));
}

#[test]
fn data_lines_join_with_newlines() {
    assert_eq!(
        data(&frames("data: first\ndata: second\ndata:\n\n")),
        ["first\nsecond\n"]
    );
}

#[test]
fn named_event_and_id_apply_to_one_frame() {
    let got = frames("event: oxap-overflow\nid: 42\ndata: {}\n\ndata: next\n\n");
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].event, b"oxap-overflow");
    assert_eq!(got[0].last_id.as_deref(), Some(&b"42"[..]));
    assert_eq!(got[1].event, b"message");
    assert_eq!(got[1].last_id, None);
}

#[test]
fn comments_and_keepalives_are_skipped() {
    assert_eq!(
        data(&frames(
            ": keepalive\n\ndata: one\n: mid-frame comment\ndata: two\n\n"
        )),
        ["one\ntwo"]
    );
}

#[test]
fn lf_crlf_and_cr_all_end_lines() {
    assert_eq!(
        data(&frames(
            "data: lf\n\rdata: crlf\r\n\rdata: cr\r\rdata: tail\r\r"
        )),
        ["lf", "crlf", "cr", "tail"]
    );
}

#[test]
fn leading_byte_order_mark_is_dropped() {
    assert_eq!(data(&frames("\u{FEFF}data: one\n\n")), ["one"]);
}

#[test]
fn one_space_after_the_colon_is_stripped_and_unknown_fields_ignored() {
    assert_eq!(
        data(&frames(
            "data:  two spaces\ndata:one\nretry: 100\nunknown: x\nnosolondata\n\n"
        )),
        [" two spaces\none"]
    );
}

#[test]
fn id_containing_nul_is_discarded() {
    let got = frames("id: a\0b\ndata: one\n\nid: 7\ndata: two\n\n");
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].last_id, None);
    assert_eq!(got[1].last_id.as_deref(), Some(&b"7"[..]));
}

#[test]
fn a_block_without_data_dispatches_nothing() {
    let got = frames("\n\nid: 1\n\ndata:\n\n");
    assert_eq!(got.len(), 1);
    assert!(got[0].data.is_empty());
    assert_eq!(got[0].last_id, None);
}

#[test]
fn unterminated_tail_is_discarded() {
    assert_eq!(data(&frames("data: one\n\ndata: two\n")), ["one"]);
}

#[test]
fn reading_one_frame_leaves_the_rest_for_the_next_call() {
    let mut reader = Frames::new("data: one\n\ndata: two\n\ndata: three\n\n".as_bytes());
    let first = reader.next_frame().expect("scan").expect("frame");
    assert_eq!(first.data, b"one");
    let second = reader.next_frame().expect("scan").expect("frame");
    assert_eq!(second.data, b"two");
    assert_eq!(reader.into_inner(), b"data: three\n\n");
}

#[test]
fn event_and_id_bytes_are_kept_verbatim() {
    let document: &[u8] = b"event: a\xFFb\nid: c\xFEd\ndata: one\n\n";
    let got = Frames::new(document)
        .collect::<std::io::Result<Vec<_>>>()
        .expect("scan");
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].event, b"a\xFFb");
    assert_eq!(got[0].last_id.as_deref(), Some(&b"c\xFEd"[..]));
}
