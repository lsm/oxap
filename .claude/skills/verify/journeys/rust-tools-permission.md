# Rust tool permission policy

Run from the repository root:

```sh
cargo test --manifest-path rust/Cargo.toml -p oxap-tools --test permission
```

`tests/permission.rs` ports the policy cases of `zig/src/tools/permission.zig`
through `oxap_tools::permission::Engine`, measured against `/workspace`. Reads
inside the root are `Allow`, writes inside it `Prompt`, and either outside it,
through `..`, or under a model-supplied `workspace_root` outside the root is
`Deny`. Shell is `Allow` only for a plain `echo`, `Deny` for `rm -rf /`, `mkfs`
or a fork bomb, and `Prompt` otherwise; an external tool prompts and a
destructive one is denied whatever its name. Arguments that are not JSON, or
that repeat a key at any depth, prompt. Bypass allows everything.

Every case outside Zig's own tests was also run through the Zig engine and
gave the same answer. The tests touch no files, credentials or network. Run
the shared baseline in `SKILL.md` as well.
