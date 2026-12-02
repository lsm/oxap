## Zig serve agent shutdown announcement journey

After changing how `oxap serve agent` announces a shutdown (Decision 0050
rule 3), build `oxap` with `zig build --build-file zig/build.zig
-Doptimize=ReleaseSafe`, then run the Go journey's `serve agent` part against it:

```sh
python3 .claude/skills/verify/scripts/go-shutdown-announcement.py --oxap zig/zig-out/bin/oxap --output-dir /tmp/oap-zig-agent-shutdown-<unique-name>
```

One `oxap serve agent --backend memory` process opens a session, starts a run,
then gets graceful twice and force once. Its output must carry exactly two
`endpoint.shutdown.started` envelopes, `graceful` then `force`, with no
`sequence` or `session_id`, and it must exit 0.

Prints `PASS` and writes every line the process sent to
`oxap-agent-lines.json`. An `oxap` built before the announcement fails because
its output carries none.
