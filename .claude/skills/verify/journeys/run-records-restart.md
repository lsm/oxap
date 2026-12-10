## Interrupted run after a hub restart journey

After changing how a reopen reads the run store (Decision 0050 rule 1),
kill a real `goxap serve --stdio --session-history <path>` mid-run and reopen the
session on a fresh one:

```sh
python3 .claude/skills/verify/scripts/run-records-restart.py --output-dir /tmp/oxap-run-restart-<unique-name>
python3 .claude/skills/verify/scripts/run-records-restart.py --hub zig/zig-out/bin/oxap --output-dir /tmp/oxap-run-restart-zig-<unique-name>
```

`--hub` drives a built `oxap` through `serve --config` instead of building `goxap`.

The script builds `goxap` and reuses the fake DeepSeek runtime from
`deepseek-native-resume.py`. The first hub starts a turn of three tool calls
and is killed with SIGKILL after all three start. At that point `<path>.runs`
must hold that run's `admitted` and `started`. The second hub reopens the
session. Its response must be `recovered` and list the run once in
`recovery.interrupted_runs` as `{run_id, cause: "restart", settled_by:
"inferred"}`, never in `active_runs`, and the run file must leave no run open
(Go rewrites it empty; Zig appends the settlement). A prompt submitted after the
reopen must run under an id other than the cut-off run's, since the restarted
hub tags its ids per process start. A close
and a second reopen on the same hub must list no interrupted run. The script
keeps both reopen states and both run-file snapshots, and prints `PASS`.

For the Rust hub, build `oxap-rust-hub` (`cargo build -p oxap-serve --bin
oxap-rust-hub` in `rust/`) and pass it with `--rust-hub rust/target/debug/oxap-rust-hub`;
the script then runs `oxap-rust-hub serve --stdio` instead of building `goxap`,
and every check above applies unchanged.
