## Zig HTTP shutdown announcement journey

After changing how the Zig HTTP hub announces a shutdown (Decision 0050
rule 3), build `oxap` with `zig build --build-file zig/build.zig
-Doptimize=ReleaseSafe`, then run the Go journey's HTTP part against it:

```sh
python3 .claude/skills/verify/scripts/go-shutdown-announcement.py --oxap zig/zig-out/bin/oxap --output-dir /tmp/oxap-zig-shutdown-<unique-name>
```

One `oxap serve --config` process with an `agent.http` binding on
`127.0.0.1:0` serves a memory adapter.
The script opens `busy` and `watch`, follows both with
`GET /sessions/{id}/events`, starts a run on `busy` and queues a second, then
posts graceful twice and force once to `/shutdown`. Each stream must carry
exactly two `endpoint.shutdown.started` frames, in order: `graceful` with the
queued run under `held`, since the Agent Service keeps a run store by default, then
`force`. Neither frame may have an `id` or `event`
line, nor a `sequence`, `session_id` or `run_id`, and the hub must exit 0.

Prints `PASS` and writes the frames each stream received to
`oxap-http-frames.json`. An `oxap` built before the HTTP announcement fails
because the streams hear nothing.
