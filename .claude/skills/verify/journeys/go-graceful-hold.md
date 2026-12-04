## Go hub graceful hold journey

After changing what a Go hub graceful shutdown does with queued prompts
(Decision 0050 rule 2), run:

```sh
python3 .claude/skills/verify/scripts/go-graceful-hold.py --output-dir /tmp/oxap-go-graceful-hold-<unique-name>
```

The script builds `goxap` (or takes `--goxap <path>`) and runs one
`goxap hub --stdio --session-history <path>` process holding a run waiting on a
permission and one queued prompt. A graceful `shutdown` must answer `draining`
with the queued run under `held` and nothing under `lost`, the `events`
subscription must receive `endpoint.shutdown.started` with mode `graceful`, the
same `held`, and no `sequence` or `session_id` (rule 3), a later submit must be
refused `shutting_down`, and once the running run is cancelled the hub must
exit 0. The run file left behind must still hold the queued run as admitted and
unsettled, with its prompt, which is what a reopen re-delivers. Go's
`run.cancelled` for the held run carries the adapter's payload unchanged, so
the script does not check its `settled_by` or `reason`. Without
`--session-history` the hub keeps no run store and lists the run under `lost`,
as the `go-shutdown-announcement` journey checks. The memory adapter refuses a
reopen in a second process, so the reopen itself is pinned by
`TestGracefulShutdownWithARunStoreHoldsTheQueuedRunAndTheNextStartRedeliversIt`.
Prints `PASS`.
