# Rust Read tool core

Run from the repository root:

```sh
cargo test --manifest-path rust/Cargo.toml -p oxap-tools
```

`tests/read.rs` ports the read cases of `zig/src/tools/file.zig`: every line
comes back as `line_no:hash|content` with the Zig Wyhash digest, a byte range
widens to whole lines numbered from the file start (`offset 8, limit 2` over
`alpha\nbravo\ncharlie\n` gives exactly line 2), a range past the 16 MiB cap is
read without loading the bytes before it, output over the cap is refused, and
images and UTF-16 files with a byte-order mark are recognised. Missing,
binary, out-of-range and escaping paths must each fail with their own error.

Run the registered Read consumer to check its structured result and recover
the full line-hashed output from the returned artifact URI:

```sh
env -i HOME="$HOME" PATH="$PATH" NODE_ENV=test \
  cargo run --locked --manifest-path rust/Cargo.toml -p oxap-tools --example read_result
code=$?
printf 'read_result exit=%s\n' "$code"
test "$code" -eq 0
```

Expect no artifact for the inline read and one artifact for the large read.
The consumer checks that the artifact contains all 3,000 line-hashed lines
and prints the recovered byte count. It keeps the workspace and artifact
directory in separate temporary paths.

The tests write files beneath a temporary workspace only; no credentials,
providers or network are used. Run the shared baseline in `SKILL.md` as well.
