## Rust hub queued-prompt re-delivery journey

After changing how a Rust hub reopen re-delivers queued prompts (Decision 0050
rule 1), build `oxap-rust-hub` with `cargo build -p oxap-serve --bin
oxap-rust-hub` in `rust/`, then run:

```sh
python3 .claude/skills/verify/scripts/rust-run-redelivery.py --hub rust/target/debug/oxap-rust-hub --output-dir /tmp/oxap-rust-run-redelivery-<unique-name>
```

The memory adapter refuses a reopen after a restart, so the script stands in
for the crash inside one `oxap-rust-hub serve --stdio --session-history <path>`
process. It starts a run that waits on a permission, queues a second prompt and
snapshots `<path>.runs`, then cancels both, closes the session and writes the
snapshot back, as if the hub had died before settling them. It reopens with
`subscribe: true`, and the reopen response line must come before the new run's
`run.started` on stdout (Decision 0050 rule 5). The reopen must
list the started run in `recovery.interrupted_runs`, pair the queued run with a
new run id in `recovery.redelivered_runs` (its `root_run_id` the queued run's
own id), list only that new id in `active_runs` as `queued` at position 1, and
report the session `queued`. The run file must then hold one `admitted` record
for the new run, with `replaces` and `root` naming the queued run and the
queued prompt kept. After the new run is cancelled the file must be empty, and
the hub must exit 0 when stdin closes. The script keeps the reopen state and
both run-file snapshots and prints `PASS`.

The same crash over HTTP, against `oxap-rust-hub serve --addr=127.0.0.1:<port>`:

```sh
python3 .claude/skills/verify/scripts/rust-run-redelivery-http.py --hub rust/target/debug/oxap-rust-hub --output-dir /tmp/oxap-rust-run-redelivery-http-<unique-name>
```

It reopens with `subscribe: true`, so the hub keeps the subscription for the
next `GET /sessions/<id>/events` and no event is published before it exists.
The reopen response must pair the queued run with a new run id, the new run
must reach `action.permission.requested` on `GET /sessions/<id>/events` (so the
hub released it after writing the response), the run file must be empty after
it is cancelled, and the hub must exit 0 after `POST /shutdown`. Prints `PASS`.
