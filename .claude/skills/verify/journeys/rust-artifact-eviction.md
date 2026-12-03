# Rust artifact eviction

Run from the repository root:

```sh
cargo build --locked --manifest-path rust/Cargo.toml -p oxap-tools --example artifact_read
python3 .claude/skills/verify/scripts/rust-artifact-eviction.py rust/target/debug/examples/artifact_read
```

The Rust SDK CI job runs this public API consumer with a temporary home and
Zig-format index. It checks eviction on configured open and write, oldest-first
ordering including ties, oversized write rejection, and age and byte limits
applied together. It also checks the exact age boundary, a future timestamp, a
negative age, and an age calculation at the minimum timestamp. Expect three
intentional exits of 1 for refused operations. Successful operations exit 0.
The printed entry and blob counts agree after a fresh process reopens the store.
