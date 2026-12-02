# Rust tool registry

Run from the repository root:

```sh
cargo test --manifest-path rust/Cargo.toml -p oxap-tools --test registry
```

`tests/registry.rs` drives `oxap_tools::registry` as the agent loop would:
the defaults list as `Shell`, `Read`, `Edit`, `Write`, each resolves by name
and an unknown name does not. Registering a held name is refused with
`DuplicateTool`, and replacing one keeps four entries with the new label. The
model sees the short description, as Zig's `toTool` sends it, with the full
schema. Each default declares the permission operation Zig declares, and the
declared `Read` is allowed inside the workspace and denied outside it. A
resolved `Write` runs its call and writes the file in a temporary workspace.

No credentials, providers or network are used. Run the shared baseline in
`SKILL.md` as well.
