# Rust Edit tool

Run from the repository root:

```sh
cargo run --locked --manifest-path rust/Cargo.toml -p oxap-tools --example write_edit_result
```

The registered Edit tool prints `edited note.txt: 2 replacement(s)` with
details showing a 12-byte input, an 8-byte result and two replacements. The
example checks the resulting file. Expect exit 0.

`tests/edit.rs` ports the cases of `zig/src/tools/edit.zig` through
`oxap_tools::tool::execute`, the way the agent loop calls it. `tools()` lists
`Read`, `Edit` and `Write` in Zig's order with Zig's Edit schema. Each of the
six operations rewrites the file on disk and answers `edited a.txt: N
replacement(s)`: find/replace counts non-overlapping matches, a line range
replaces whole lines and adds a newline only when content lacks one and text
follows, insert counts zero, and the hash operations apply only when the
hashes match. Every refusal (empty or absent find, invalid or out-of-bounds
lines, a stale or uppercase hash, an unknown operation, a missing file, an
escaping path, a binary file) answers `Tool execution failed: NAME` with Zig's
error name and leaves the file byte-for-byte unchanged.

The tests write files beneath a temporary workspace only; no credentials,
providers or network are used. Run the shared baseline in `SKILL.md` as well.
