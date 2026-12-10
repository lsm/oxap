# Rust Pi adapter

Follow shared setup and the verification mutex in SKILL.md. Run from the
repository root.

```sh
(cd rust && cargo test -p oxap-adapter-pi --test adapter_open)
(cd rust && cargo test -p oxap-adapter-pi --test reopen_binding)
(cd rust && cargo test -p oxap-adapter-pi --all-features)
```

`tests/fixtures/go-descriptor.json` is the capability descriptor Go's
`pi.Adapter.Probe` marshals. The test compares the endpoint identity and the
support levels Rust serves today against the Go descriptor. The launch test
checks that Pi starts with extensions disabled.

`tests/reopen_binding.rs` holds cases probed against Go's `readBinding`
with a throwaway test in `go/adapter/pi` that writes a session file and prints
the error each binding returns. To see it bite, read one byte more of an
unterminated header (`HEADER_LIMIT + 1` to `+ 2`, or `<=` to `<` on the
unterminated branch): the 64 KiB test must fail. Decode the header with
`String::from_utf8_lossy`: the replacement-character test must fail. Ignore an
unknown binding member: the refusal test must fail.

## Native open, state and close on Linux

```sh
cargo test --locked --manifest-path rust/Cargo.toml -p oxap-adapter-pi --test session_open --test session_shutdown -- --nocapture
zig build --build-file zig/build.zig -Doptimize=ReleaseSafe
python3 .claude/skills/verify/scripts/pi-idle-session-zig.py zig/zig-out/bin/oxap
```

Both entry points start the same synthetic Pi RPC child with no provider
credentials. Require idle state with model `fixture/fixture-model`, refusal
of a process already streaming at open, and refusal when the native session
identity changes. The child's log must end with EOF in each case. The Rust
tests also check worker exit after close and drop, an unsolicited native
event during a state read, reporting a crashed child’s exit status, and binding text for a path with markup and Unicode
separators. Rust reads
once to open and once to answer state. Zig makes an additional state read
when it publishes the open response. Reopen and settings remain unavailable on the Rust adapter.

## Native prompt submission

```sh
cargo test --locked --manifest-path rust/Cargo.toml -p oxap-adapter-pi --test session_submit -- --nocapture
python3 .claude/skills/verify/scripts/pi-run-lifecycle-zig.py zig/zig-out/bin/oxap
```

The Rust consumer opens the public adapter and submits against a synthetic Pi
RPC child. It requires successful admission when native start arrives before
the prompt response, sequential completion of two prompts with distinct run
IDs, and exactly one terminal event for each run. It checks the active run
in session state, rejects a competing prompt and a slash command, and
requires one terminal failure when a session closes during an active prompt.
The Rust consumer and Zig CLI also replay the pinned streaming-deltas case.
Require two ordered content deltas, reasoning then text, with the final
response's message ID and one terminal completion. Four malformed assistant
updates must each fail once. An empty final block list uses the streamed text.
For the pinned tool-lifecycle recording, both entry points check two
interleaved calls, each follow-up's reply link, progress, one tool result and
one tool error. A final tool block must reuse the public call ID. An open
call fails before normal completion and is cancelled before an inferred
process failure. With the same final-message error code, a malformed block
cancels an open tool and an unresolved call reference fails it as incomplete.
The served backend parity journey runs the contested two-open-calls fixture
through Go, Rust and Zig. Its separate Pi cancellation case runs through Go
and Zig.
