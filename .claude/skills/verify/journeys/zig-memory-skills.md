# Zig memory skills

Run the adapter consumer and the public validator CLI from the repository root:

```sh
zig build --build-file zig/build.zig run-memory-skills-example -Doptimize=ReleaseSafe
zig build --build-file zig/build.zig install -Doptimize=ReleaseSafe
python3 .claude/skills/verify/scripts/zig-skills-fixtures.py
```

Require exit 0 from each command. The consumer prints four catalogs and one
refusal. The scripted skill is enabled at idle and while the choice is queued,
disabled when that run starts, and enabled again after it settles. The
inactive skill stays disabled in all four catalogs. A steer carrying skill
choice returns `run.skill_selection unsatisfiable`. The validator CLI must
match the exact diagnostic codes and exit status of the 19 shared fixtures.

The raw endpoint still omits both skill capabilities. The hub serves them over
[stdio and HTTP](zig-hub-skills.md). Check all three raw endpoints with the
[backend parity journey](backend-parity.md).
