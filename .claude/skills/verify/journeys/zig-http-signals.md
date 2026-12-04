## Zig HTTP hub signals journey

After changing how the Zig HTTP hub takes a signal (Decision 0050 rule 4),
build `oxap` with `zig build --build-file zig/build.zig -Doptimize=ReleaseSafe`,
then run:

```sh
python3 .claude/skills/verify/scripts/zig-http-signals.py --oxap zig/zig-out/bin/oxap --output-dir /tmp/oxap-zig-http-signals-<unique-name>
```

One `oxap serve --config` process, an `agent.http` binding on `127.0.0.1:0`
with an empty temporary HOME, opens
`busy` on its memory adapter and starts a run that waits on a permission. The
first SIGINT must print `shutting down gracefully; still active: busy/<run>;`
on stderr, refuse a new submit `503 shutting_down`, and leave the process
running. The second SIGINT must print `forced shutdown; cut off: busy/<run>`
and end the process. Prints the exit code, the stderr lines and `PASS`; the
full stderr is kept in `oxap-stderr.txt`. No provider or credential is used.
