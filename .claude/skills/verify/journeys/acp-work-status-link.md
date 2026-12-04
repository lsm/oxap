# ACP session links over stdio

Follow the shared setup and verification mutex in SKILL.md. From the repository
root, build Zig OXAP and run the same hub exchange against Go and Zig:

```sh
zig build --build-file zig/build.zig install -Doptimize=ReleaseSafe --prefix "$EVIDENCE/oapx"
OAP_OAPX_BIN="$EVIDENCE/oapx/bin/oxap" go test ./go/cmd/goxap \
  -run '^TestHubStdioACPWorkStatusLink$' -count=1 -v
```

The fixture agent answers `session/new` with the ID `a/b c%d é`. Both lookups
of `work.status` must return `acp://sessions/a%2Fb%20c%25d%20%C3%A9`. Both
subtests must pass. A skipped Zig subtest leaves that binary unverified.

For a live check, register two `acp` entries for the Copilot CLI with
`args: ["--acp", "--model=<id>"]`, different working directories and
`any_directory: true`. Open one session on each, read `work.status`, restart the
hub with the same `--session-history`, reopen the first with `reopen: true`, and
read `work.status` again. The link must not change, and `/session info` must
show the same ID and workspace.
