# Rust auth argument errors

On Linux, use Zig and Rust hub binaries built from the tree under verification.
From the repository root, run:

```sh
NODE_ENV=test python3 .claude/skills/verify/scripts/rust-auth-usage.py \
  zig/zig-out/bin/oxap rust/target/debug/oxap-rust-hub
```

Expect 12 calls with exit 1 in both CLIs and zero mismatches. Missing and
unknown verbs and invalid arguments show all four auth synopses and
`error: InvalidArgument` on stderr, with empty stdout. The comparison uses each
binary's name and checks the auth lines of the usage output. For Zig, it checks
the diagnostic line before the optional Debug error trace. `logout` is rejected
by both standalone CLIs. Each invocation runs in a throwaway home and must leave
it without an auth state directory.
