# Rust Read and Write tool wiring

Run from the repository root:

```sh
cargo test --manifest-path rust/Cargo.toml -p oxap-tools --test tool
```

`tests/tool.rs` drives `oxap_tools::tool` the way the agent loop does: a
provider `ToolCall` in, a `ToolResult` out. `tools()` names `Read`, `Edit` and `Write`
with Zig's required arguments. A Write call writes the file and answers
`wrote 5 bytes to a.txt`, or `ok 5 a.txt` when compact. A Read call answers
with hashed lines of the widened range (a float offset is truncated, a
negative one reads from the start), and an image answers with a caption and
the base64 image. Bad JSON, a missing or mistyped argument, an escaping path,
a relative root and a missing file each answer an error result naming Zig's
error. A UTF-16 file with a broken surrogate names Zig's three surrogate
errors, and an over-long name, a file used as a directory and a write to a
directory name `NameTooLong`, `NotDir` and `IsDir` from Zig's errno table. A
call to any other tool returns `None`.

The tests write files beneath a temporary workspace only; no credentials,
providers or network are used. Run the shared baseline in `SKILL.md` as well.
