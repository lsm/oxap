## Queued prompt re-delivered after a hub restart journey

After changing how a reopen re-delivers queued prompts (Decision 0050 rule 1),
kill a real `goap hub --stdio --session-history <path>` with a prompt queued and
reopen the session on a fresh one:

```sh
python3 .claude/skills/verify/scripts/run-redelivery-restart.py --output-dir /tmp/oap-run-redelivery-<unique-name>
```

The script builds `goap` and serves a fake OpenCode server from its own process,
so the native session outlives both hubs. The first hub starts a run that never
ends, queues a second prompt and is killed with SIGKILL. `<path>.runs` must then
hold three records. The second hub reopens the session. Its response must list
the cut-off run in `recovery.interrupted_runs`, pair the queued run with a new
run id in `recovery.redelivered_runs` (its `root_run_id` the queued run's own
id), list only that new id in `active_runs` as `queued` at position 1, and report
the session `queued`. The OpenCode server must receive the queued prompt a
second time, with `delivery: "queue"`, and the new run must start and complete.
The run file must then empty, and the hub must exit 0 when stdin closes. The
script keeps the reopen state, both run-file snapshots and both hubs' stdio
lines, and prints `PASS`.

The second hub's subscription replays from cursor 0, so it can see
`run.completed` a moment before the hub writes that run's settlement; the script
waits up to 10 s for the run file to empty rather than reading it at the
terminal.
