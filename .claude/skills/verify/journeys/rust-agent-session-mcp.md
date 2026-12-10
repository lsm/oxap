# Rust agent session with attached MCP sources

A native Rust agent session opens the process and remote MCP sources its open
names, lists and calls their tools, and closes them with itself. This journey
drives it through the adapter contract, and `rust-served-native-session.md`
through the Rust server, against a Python stdio peer and a loopback HTTP peer. It needs `python3` on
`PATH`, no credential and no network.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-adapter-oxap --test session mcp::)
```

Require four passing tests. Every run's trace, with the tool list, goes through
the shared validator. They must show that:

- the session state and tool list name the native source and both attached ones,
  each tool with its own source, and a session opened without sources lists only
  the host's tools;
- each call reaches its own source, its result reaches the model, and its events
  carry that source's id;
- closing the session ends the process and sends HTTP `DELETE` with the peer's
  session id;
- in `ask` mode a call waits for the responder, and a denied one never reaches
  the peer;
- cancelling a run sends the peer `notifications/cancelled` and leaves the
  session usable, and dropping the session during a call fails the run and ends
  the process;
- an open that names a reserved id, an unlisted environment variable, an
  unconfigured remote, or a source whose tool shares a host tool's name is
  refused with the source's id, and a server that does not answer fails the open.

To see these bite, delete `self.tools.mcp.close();` in `close` in
`rust/adapter/oxap/src/session.rs`: the first test must fail. Delete
`self.0.tools.mcp.close();` in `drop` there: the cancel and drop test must fail.
In `rust/adapter/oxap/src/tools.rs` delete the `refuse_duplicates` line: the
refusal test must fail. Restore each file afterwards.
