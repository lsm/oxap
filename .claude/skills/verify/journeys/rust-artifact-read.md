# Rust artifact reads and listing

Run from the repository root:

```sh
cargo build --locked --manifest-path rust/Cargo.toml -p oxap-tools --example artifact_read
python3 .claude/skills/verify/scripts/rust-artifact-read.py rust/target/debug/examples/artifact_read
```

The Rust SDK CI job runs this consumer of the public store API with an isolated
environment and a temporary Zig-format index. Expect one missing-blob and three
corrupt-blob exits of 1, followed by four exits of 0. The successful read returns
the original binary bytes and reference. A fresh process lists two artifacts in
index order with the updated access time. The MIME and ID prefix filters
return one matching artifact and zero artifacts for conflicting filters.
