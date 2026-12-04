## Rust hub run records journey

After changing what the Rust hub writes to its run store (Decision 0050's
restart records), build `oxap-rust-hub` with `cargo build -p oxap-serve --bin
oxap-rust-hub` in `rust/`, then drive it over the built-in memory adapter:

```sh
python3 .claude/skills/verify/scripts/rust-run-records.py --hub rust/target/debug/oxap-rust-hub --output-dir /tmp/oxap-rust-run-records-<unique-name>
```

The script runs `oxap-rust-hub serve --stdio --session-history <path>`, opens a
session, starts a run that waits on a permission, queues a second prompt, then
reads `<path>.runs` and checks its CRC framing. It must hold `admitted` and
`started` for the running run and `admitted` with the submit request for the
queued one, in that order. After both runs are cancelled the file must hold no
record. The hub must exit 0 when stdin closes. Both snapshots are kept as JSON
in the output directory; the records must match what the Go hub writes for the
same steps, field for field. Require exit 0 and `PASS`.
