# Rust artifact writes

Run from the repository root:

```sh
cargo build --locked --manifest-path rust/Cargo.toml -p oxap-tools --example artifact_write
python3 .claude/skills/verify/scripts/rust-artifact-write.py rust/target/debug/examples/artifact_write
```

The Rust SDK CI job runs this consumer of `ArtifactStore` against a temporary
directory. Two processes write the same binary payload. The second reopens the
index, repairs a blob with an extra suffix and updates its description. Both
return the same Zig-style SHA-256 reference. The journey checks the exact blob
bytes, reference fields, index fields, original creation time and deduplicated
file count. Expect two exits of 0 and one index entry after each write. The
consumer runs with an isolated environment and needs no provider credentials.

Read and list have a separate artifact-store journey. Eviction and shell spill
will have separate verification once wired.
