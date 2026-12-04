# Rust Pi corpus codec

Follow shared setup and the verification mutex in SKILL.md. Run from the
repository root.

```sh
(cd rust && cargo test -p oxap-adapter-pi --test corpus)
(cd rust && cargo test -p oxap-adapter-pi --all-features)
```

`tests/corpus.rs` reads the pinned Pi corpus named by the harness catalog. It
checks the manifest and every case's provenance against the catalog's current
and `corpus_from` sources, and that every corpus file is listed. Each
Pi-to-host frame goes through the production `read_frame` and `decode_frame`.
Each host-to-Pi command is decoded strictly, validated, and re-encoded with the
production `encode`; the bytes must equal the recorded line exactly. Mapping,
omission, action and ledger-label evidence follow Go's `TestPiEvidenceCorpus`.

It does not yet replay a case through a session and compare the OAP trace with
`expected-oxap.json`; the Rust session does not exist yet. Extend this journey
when it does.

To see it bite, swap two keys in any host-to-Pi `raw` object of a corpus
case: the test must fail with "is not canonical outbound JSON". Rename the
`"extension_ui_request"` arm in `decode_frame` so the frame falls through to
event decoding: the test must fail with "production decode gave". Restore
both and it must pass.
