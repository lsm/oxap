## Interrupted run after a hub restart journey

After changing how a reopen reads the run store (Decision 0050 rule 1),
kill a real `goap hub --stdio --session-history <path>` mid-run and reopen the
session on a fresh one:

```sh
python3 .claude/skills/verify/scripts/run-records-restart.py --output-dir /tmp/oap-run-restart-<unique-name>
python3 .claude/skills/verify/scripts/run-records-restart.py --hub zig/zig-out/bin/oxap --reuses-ids --output-dir /tmp/oap-run-restart-zig-<unique-name>
```

`--hub` drives a built `oxap` (or any hub that takes `serve --stdio`) instead of building `goap`.

The script builds `goap` and reuses the fake DeepSeek runtime from
`deepseek-native-resume.py`. The first hub starts a turn of three tool calls
and is killed with SIGKILL after all three start. At that point `<path>.runs`
must hold that run's `admitted` and `started`. The second hub reopens the
session. Its response must be `recovered` and list the run once in
`recovery.interrupted_runs` as `{run_id, cause: "restart", settled_by:
"inferred"}`, never in `active_runs`, and the run file must leave no run open
(Go rewrites it empty; Zig appends the settlement). A prompt submitted after the
reopen must run under an id other than the cut-off run's, since the restarted
hub tags its ids per process start. `oxap` reuses the cut-off run's `run-<n>`
until its adapters tag ids the same way, so its command passes `--reuses-ids`,
which asserts that reuse instead; once the ids are tagged that assertion fails
and the flag is dropped. A close
and a second reopen on the same hub must list no interrupted run. The script
keeps both reopen states and both run-file snapshots, and prints `PASS`.

For the Rust hub, build `oap-rust-hub` (`cargo build -p oxap-serve --bin
oap-rust-hub` in `rust/`) and pass it with `--hub rust/target/debug/oap-rust-hub`;
the script then runs `oap-rust-hub serve --stdio` instead of building `goap`,
and every check above applies unchanged.
