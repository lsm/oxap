# Go memory selection constraints

With the Verify skill's isolated setup and lock, run from the repository root:

```sh
python3 .claude/skills/verify/scripts/go-memory-unexcludable.py
go run ./go/cmd/goxap check
```

The consumer drives the raw Go endpoint. Expect one descriptor listing
`scripted_tool` as unexcludable, three `unsatisfiable` refusals with the
offending name, and a started run for an allowlist naming the scripted tool.
Require both commands to exit zero. The shared fixtures also cover skill
refusals, a name disclosed only through the constraint, and unmatched denylists.
