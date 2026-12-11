## Rust shared transcript pager journey

From the repository root, run:

```sh
python3 .claude/skills/verify/scripts/rust-transcript-pager.py --output-dir /tmp/oxap-rust-transcript-pager-<unique-name>
```

The script runs `fixtures/rust-transcript-pager.go` against Go's
`adapter.TranscriptPage`, and builds `fixtures/rust-transcript-pager.rs` in a
throwaway crate against Rust's `oxap_adapter::transcript_page`. Both page the
same five items, two per page, through the cursor each page returns: two
messages, a compaction and a message sharing one offset (`e80`, `e80.1`), and
a message larger than a page, which must come alone and cut on a code point.
A last read passes the final cursor with only the newest item held.

Require exit 0 and `PASS`. `go.jsonl` and `rust.jsonl` must be byte for byte
the same, cursors included, so a cursor either tree mints reads on in the
other. No endpoint is involved: no Rust adapter serves `transcript.load` yet.
