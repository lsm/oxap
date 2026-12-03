# Rust artifact retention and configured stores

Run from the repository root:

```sh
cargo build --locked --manifest-path rust/Cargo.toml -p oxap-tools --example artifact_evict
python3 .claude/skills/verify/scripts/rust-artifact-evict.py rust/target/debug/examples/artifact_evict
```

The Rust SDK CI job runs a public API consumer in separate processes with
temporary home, explicit, and working-directory roots. Expect opening a capped
store to remove the least recently accessed blob and age eviction to keep the
exact cutoff. An oversized write exits 1 with `ArtifactTooLarge` and leaves
the existing blob intact. A successful write evicts the older blob, and a
fresh process sees the surviving bytes and index entry.
