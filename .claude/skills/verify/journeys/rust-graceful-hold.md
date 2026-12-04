## Rust hub graceful hold journey

After changing what a Rust hub graceful shutdown does with queued prompts
(Decision 0050 rule 2), build `oxap-rust-hub` with `cargo build -p oxap-serve
--bin oxap-rust-hub` in `rust/`, then run:

```sh
python3 .claude/skills/verify/scripts/rust-graceful-hold.py --hub rust/target/debug/oxap-rust-hub --output-dir /tmp/oxap-rust-graceful-hold-<unique-name>
```

One `oxap-rust-hub serve --stdio --session-history <path>` process holds a run
waiting on a permission and one queued prompt. A graceful `shutdown` must
answer `draining` with the queued run under `held` and nothing under `lost`,
the `events` subscription must receive `endpoint.shutdown.started` with mode
`graceful`, the same `held`, and no `sequence` or `session_id` (rule 3),
the queued run's `run.cancelled` must carry `settled_by: "inferred"` and the
reason `held for the next start`, a later submit must be refused `shutting_down`, and once the running run is
cancelled the hub must exit 0. The run file left behind must still hold the
queued run as admitted and unsettled, with its prompt, which is what a reopen
re-delivers (see the `rust-run-redelivery` journey; the memory adapter
refuses a reopen in a second process). Prints `PASS`.
