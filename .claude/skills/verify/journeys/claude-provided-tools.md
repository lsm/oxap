# Tools and pictures the client gives Claude Code

Follow the shared Verify setup. This check is live: run it on a machine where
the Claude Code CLI is already signed in, under the real home. It spends two
short turns on that login. It provides one tool named `Bash` while the CLI's own `Bash` is on,
which the provided tool must displace.

```sh
zig build --build-file zig/build.zig install -Doptimize=ReleaseSafe --prefix "$EVIDENCE/oxap"
go build -o "$EVIDENCE/goxap" ./go/cmd/goxap
python3 .claude/skills/verify/scripts/claude-provided-tools.py "$EVIDENCE/oxap/bin/oxap"
python3 .claude/skills/verify/scripts/claude-provided-tools.py "$EVIDENCE/goxap" --hub go
```

The endpoint must advertise `action.tools.provide` as native with its limits,
list the provided tool before the first turn,
send the model's call to the client as `action.call.requested`, and finish the
run with a reply that contains the random value the client answered and the colour
of the blue picture beside it. A second turn
carries a plain red picture inline, and its reply must name that colour. Expect
five `PASS` lines and a final `PASS` per binary.
