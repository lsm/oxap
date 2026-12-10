## Rust hub withdraw_held journey

After changing how a Rust hub reopen withdraws held prompts (Decision 0050
rule 5), build `oxap-rust-hub` with `cargo build -p oxap-serve --bin
oxap-rust-hub` in `rust/`, then run:

```sh
python3 .claude/skills/verify/scripts/rust-run-withdraw.py --hub rust/target/debug/oxap-rust-hub --output-dir /tmp/oxap-rust-run-withdraw-<unique-name>
```

Like the re-delivery journey, the script stands in for the crash inside one
`oxap-rust-hub serve --stdio --session-history <path>` process: a run waiting on
a permission plus one queued prompt (the memory adapter holds only one), the
run file snapshotted, both cancelled, the session closed, and the snapshot
written back. A reopen naming `withdraw_held: ["run-never-admitted"]` must be
refused `invalid_request` naming that id, with the run file byte-for-byte
unchanged. A reopen naming the queued prompt must then list it
`{previous_run_id, root_run_id, withdrawn: true}` with no `run_id`, still
report the cut-off run interrupted, list no active run, report the session
`idle` rather than `queued`, and leave no run open in the run file (it
compacts to empty once every run is settled), so nothing was re-sent. The hub must exit 0. Prints `PASS`. Withdrawing one
prompt while re-delivering another is pinned by
`a_reopen_withdraws_a_held_prompt_by_its_current_or_root_id_and_sends_the_rest`.

`--hub zig/zig-out/bin/oxap` runs the same journey against `oxap serve
--stdio`, with every check unchanged. `oxap` appends to the run file rather
than compacting it, and writes at its own offset after the snapshot is written
back, so the script drops the NUL gap that leaves before reading records.
