# Protocol identity on the wire

Each tree spells the protocol name, wire version and profile names once, and
derives the rest from that. Use this journey when that identity changes or when
code that writes it moves. Use the isolation in `SKILL.md` and run it on the
merge candidate, or on the same tree built on a build host.

```sh
zig build --build-file zig/build.zig -Doptimize=ReleaseSafe
python3 .claude/skills/verify/scripts/protocol-identity.py zig/zig-out/bin/oxap
go run ./go/cmd/goxap conformance --command "go run ./go/cmd/goxap serve agent"
```

The script starts `oxap serve --config` with raw Agent and Provider stdio over
the memory adapter, with a temporary HOME and no credentials. It checks the
protocol, version and profile of an Agent initialize reply and a Provider model
list reply, the refusal text for an unsupported version, and the refusal text
for an envelope naming another protocol, and the `unsupported_version` code
for an envelope at another version. It prints PASS or FAIL per check and exits
0 only when all five pass. Run it against the base branch's binary too
when a change must leave the wire unchanged, and compare the output.

The Go conformance run sends its framing probe built from `go/protocol`.
Require exit 0 and no failed check.
