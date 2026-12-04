# Rust memory skills

Run the public adapter consumer and validator CLI from the repository root:

```sh
cargo run --locked --manifest-path rust/Cargo.toml -p oxap-adapter --example memory_skills
python3 .claude/skills/verify/scripts/rust-skills-fixtures.py
```

Require both commands to exit 0. The consumer must show four catalogs and one
refusal. The scripted skill stays on while the selected run is queued, turns
off when the run starts, and returns to its default when the run settles. The
inactive skill stays off throughout. The consumer rejects a steer carrying a
skill choice with `run.skill_selection unsatisfiable`. The validator must match
the manifest's exact diagnostics and exit status for each skill fixture.

The adapter publishes both capabilities through its library descriptor. Served
descriptors omit the capabilities during the rollout. See the
[served backend parity journey](backend-parity.md) for those descriptors.
