## Zig hub run records journey

After changing what `oxap serve` writes to its run store (Decision 0050's
restart records), build `oxap` and drive the real binary over the built-in
memory adapter:

```sh
zig build --build-file zig/build.zig -Doptimize=ReleaseSafe
python3 .claude/skills/verify/scripts/zig-run-records.py --oxap zig/zig-out/bin/oxap --output-dir /tmp/oxap-zig-run-records-<unique-name>
python3 .claude/skills/verify/scripts/zig-run-records.py --oxap zig/zig-out/bin/oxap --shutdown --output-dir /tmp/oxap-zig-run-records-shutdown-<unique-name>
```

The script runs `oxap serve --config` with a `session_history` path and a temporary
HOME, opens a session, starts a run that waits on a permission, queues a second
prompt, then reads `<path>.runs` and checks its CRC framing. It must hold
`admitted` and `started` for the running run and `admitted` with the submit
request for the queued one, in that order, as `goxap hub` writes them. After
both runs are cancelled no run may be open; the Zig store compacts by appending,
so the file can still hold the settled records. With `--shutdown` it asks for a graceful
shutdown instead, which cancels the queued run, must list it under `held` in
the answer, and must send the `events` subscription `endpoint.shutdown.started`
with mode `graceful`, the same `held`, and no `sequence` or `session_id`, then
closes stdin, which forces
the running one; both runs must still be open in the file, because a run a
shutdown ends keeps no `settled` record. The hub must exit 0 when stdin closes.
It retains both snapshots as JSON in the output directory and prints `PASS`.
