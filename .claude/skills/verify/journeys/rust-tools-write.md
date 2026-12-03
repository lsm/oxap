# Rust Write tool core

Run from the repository root:

```sh
cargo run --locked --manifest-path rust/Cargo.toml -p oxap-tools --example write_edit_result
```

The registered Write tool prints `ok 12 note.txt` and structured details with
`written_bytes: 12` for a UTF-8 note. The example checks the saved file and
continues through the registered Edit tool. Expect exit 0.

`tests/write.rs` ports the write cases of `zig/src/tools/file.zig`: a write
reports `wrote 5 bytes to a.txt`, or `ok 5 a.txt` with compact output, and the
file then holds exactly the content with mode `0600`. A shorter second write
replaces the whole file. A path outside the root, a `..` path and a path
through a symbolic link are refused with `PathEscapesWorkspace` and create
nothing; a missing parent directory fails with `NotFound`.

The tests write files beneath a temporary workspace only; no credentials,
providers or network are used. Run the shared baseline in `SKILL.md` as well.
