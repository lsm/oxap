# Rust OpenCode session lifecycle

Follow shared setup and the verification mutex in SKILL.md. Use Linux for
the Zig reference. From the repository root:

```sh
cargo test --locked --manifest-path rust/Cargo.toml -p oxap-adapter-opencode --test session_open
zig build --build-file zig/build.zig -Doptimize=ReleaseSafe
python3 -B .claude/skills/verify/scripts/opencode-idle-session.py zig/zig-out/bin/oxap
```

The public Rust adapter and the Zig served endpoint both create a session
over loopback and subscribe to its native event stream. Require the requested
public identity, idle state, the server's recorded model and socket EOF after
close. The Rust consumer also checks EOF before `server.connected`,
subscription cleanup on drop and the advertised lifecycle operations.
Send foreign events while the Rust session is idle. The peer must deliver
the full burst, and closing the session must still end the event stream.

An exhausted request deadline must return without connecting. A peer that
accepts the socket and stalls the request body must release the caller
within the request deadline. Use `--test session_open open_timeout` to isolate
these checks.

The submit check sends native start and settlement frames before the HTTP
receipt. Use `--test session_open submit_` to check that the caller receives
one ordered lifecycle and the session returns to idle. The fixture also checks
that a synthetic subagent delivery leaves the active run intact and that an
injected runtime works with both opaque and already-prefixed prompt IDs.

Build the `submit_prompt` example with the same isolated environment as the
Rust OpenCode HTTP client journey. In that journey's loopback command,
replace `observe_prompt` with `submit_prompt`. Require exit 0, one accepted
prompt, four ordered deltas, three linked tool action events before run
completion, and idle state.
The reasoning and text deltas must reconstruct the two final fixture parts
without repeated prefixes. Require stop reason `stop`. This checks the public session API.

The receipt failure case sends a matching delivery before closing the prompt
connection, returning a native refusal, or returning a foreign receipt. Require
a queued admission and one sequence-1 failure for the same run in each case.
Require inferred provenance only when the receipt is missing. The submission
must expose no start event and the native subscription must close. The peer
may see EOF or a TCP reset because shutdown can race with the reader consuming
the early delivery frame. Both close the connection. A read timeout or any
received bytes still fail this check.

Run the same example against the missing and foreign receipt fixture:

```sh
python3 -B .claude/skills/verify/scripts/opencode-submit-receipt.py rust/target/debug/examples/submit_prompt
```

Require exit 0 with one queued admission and one terminal failure per case.

Use `--test session_open queued_prompt` to check an explicit queue request,
the automatic queue behind a running prompt, queue-full rejection, and
promotion with and without a preceding terminal frame. Run the same public
example with the two-prompt loopback peer:

```sh
python3 -B .claude/skills/verify/scripts/opencode-submit-queue.py rust/target/debug/examples/submit_prompt
```

Require exit 0 with one started admission, one queued admission, two
starts, two completions, and idle state after the second settlement.

Use `--test session_open submit_` to check progress and both native tool
outcomes. Require the request, start, and outcome to share a portable tool
call ID, and verify each reply links to the preceding action it answers.
Require unfinished tools to omit progress from terminal action payloads.
A second native outcome for a settled call must fail the run with
`opencode_invalid_tool_lifecycle`.

Require the completed fixture run to report two total tokens from the
native step. Use the OpenCode step retry delay journey to verify a native
step failure at execution settlement through the public Rust adapter.
