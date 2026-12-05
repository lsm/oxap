# Rust memory session selection

Follow the shared isolation and mutex setup in `SKILL.md`. Build the Rust hub
and drive the served memory adapter over stdio:

```sh
cargo build --locked --manifest-path rust/Cargo.toml -p oxap-serve --bin oxap-rust-hub
rust_target=$(cargo metadata --manifest-path rust/Cargo.toml --format-version=1 --no-deps | jq -r .target_directory)
python3 .claude/skills/verify/scripts/go-memory-session-selection.py "$rust_target/debug/oxap-rust-hub"
```

Require PASS and exit 0. Open, state and reopen report both opening choices.
The excluded skill stays disabled across reopen, and changing the retained
skill or tool choice is refused with its own wire error. If both change, the
skill refusal is reported first. A Codex entry without either feature also
refuses the skill choice first without starting its executable. CI checks the session selection validator
fixtures, including a completed call outside the advertised catalog that the
retained choice permits.
