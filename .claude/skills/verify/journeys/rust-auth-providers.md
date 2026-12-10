# Rust auth providers

Build both binaries on Linux, then run from the repository root:

```sh
python3 .claude/skills/verify/scripts/rust-auth-providers.py \
  zig/zig-out/bin/oxap rust/target/debug/oxap-rust-hub
```

Both CLIs run with temporary homes and must exit 0 with identical text and
JSON, with and without the fixture. The script prints exit codes and counts.
