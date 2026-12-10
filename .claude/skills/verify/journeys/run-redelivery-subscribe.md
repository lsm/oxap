## Re-delivered run seen by an open-time subscription journey

After changing when a reopen re-delivers queued prompts relative to the
subscription a compound open makes, run from the repository root:

```sh
python3 .claude/skills/verify/scripts/run-redelivery-subscribe.py --output-dir /tmp/oxap-run-redelivery-subscribe-<unique-name>
```

The script builds `goxap` and drives one `goxap serve --stdio --session-history
<path>` over the memory adapter. It opens and closes a session, appends a framed
`admitted` record with a queued prompt to `<path>.runs`, then reopens the
session with `subscribe: true`. The reopen must pair `run-kept` with a new run
id in `recovery.redelivered_runs`, and the first envelope the open-time
subscription writes must be that run's `run.started` at sequence 1. It keeps
the hub's stdio lines and the reopen state, and prints `PASS`.

The memory adapter keeps a closed session only in its own process, so this
stands in for a restart: the record is what a crash would have left.
