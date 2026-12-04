# Rust tool output through the artifact store

Run from the repository root:

```sh
cargo build --locked --manifest-path rust/Cargo.toml -p oxap-tools --example artifact_spill
env -i PATH=/usr/bin:/bin NODE_ENV=test rust/target/debug/examples/artifact_spill
code=$?
printf 'artifact_spill exit=%s\n' "$code"
test "$code" -eq 0
```

A caller supplies an explicit store to the Rust tool executor. Small Shell and
Read results stay inline. Each large result returns one SHA-256 artifact
reference and names its URI in the preview. The consumer reopens the store,
retrieves each artifact by ID and compares every byte, including Shell stderr
and all line hashes from Read. Expect exit 0, two recovered artifacts and zero
fallback files. The consumer uses temporary state and workspace directories.

Use the Shell and Read journeys to verify the default file-backed behavior.
