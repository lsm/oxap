# Rust tool permission approvals

Run from the repository root:

```sh
cargo test --manifest-path rust/Cargo.toml -p oxap-tools --test permission_approval
```

`tests/permission_approval.rs` ports the approval cases of
`zig/src/tools/permission.zig` through `oxap_tools::permission::Engine::open`
with a permissions file under a temporary directory. A call the policy already
allows or denies never reaches the approver; a prompting call asks it once, and
with no approver it is rejected. An always answer with a path or command scope
is saved as `{"decisions":[...]}` in Zig's shape, with a relative path stored
in its absolute form, and a reopened engine answers from it without asking. An
always answer that has no scope, or whose file cannot be written, answers once.
A remembered answer never outranks a destructive call or a foreign
`workspace_root`. A file written in Zig's shape loads, and one that will not
parse is refused.

Sessions sharing one file keep each other's answers, also when they save at the
same moment. The newer answer for a rule wins, and an answer removed from the
file is not written back by a session that had read it.

The tests touch only their temporary directories, never `~/.oxap`. Run the
shared baseline in `SKILL.md` as well.
