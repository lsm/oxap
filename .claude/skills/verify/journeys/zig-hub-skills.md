# Zig hub skills

Run from the repository root using the isolated Verify setup:

```sh
zig build --build-file zig/build.zig install --prefix "$EVIDENCE/zig" -Doptimize=ReleaseSafe
python3 .claude/skills/verify/scripts/hub-skills.py "$EVIDENCE/zig/bin/oxap"
```

Require exit 0. The consumer starts a memory hub on each transport and reads
the same two skills over stdio `skills` and HTTP `GET /sessions/{id}/skills`.
Capabilities carry OXAP request and response IDs. HTTP refusals carry OXAP error IDs.
The catalog carries the advertised revision. The scripted skill starts enabled
and is disabled by either a submit or an opening message. The inactive skill
stays disabled. A steer carrying a choice is refused and cancelling the run
restores the default catalog. Each transport returns `unknown_session` for a missing session
and exits successfully. The Linux hub differential CI job runs this journey.

Raw stdio retains its own revision and refuses an open that cites the hub revision.
