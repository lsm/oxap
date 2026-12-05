# Rust Pi corpus codec

Follow shared setup and the verification mutex in SKILL.md. Run from the
repository root.

```sh
(cd rust && cargo test -p oxap-adapter-pi --test corpus)
(cd rust && cargo test -p oxap-adapter-pi --all-features)
```

`tests/corpus.rs` reads the pinned Pi corpus named by the harness catalog. It
checks the manifest and every case's provenance against the catalog's current
and `corpus_from` sources, and that every corpus file is listed. Each
Pi-to-host frame goes through the production `read_frame` and `decode_frame`.
Each host-to-Pi command is decoded strictly, validated, and re-encoded with the
production `encode`; the bytes must equal the recorded line exactly. Mapping,
omission, action and ledger-label evidence follow Go's `TestPiEvidenceCorpus`.

Full Rust session replay against `expected-oxap.json` follows the run port.
To check lifecycle parity before session wiring, drive the Rust reducer with
a fixture Pi process and check two recorded runs in both implementations:

```sh
cargo test --locked --manifest-path rust/Cargo.toml -p oxap-adapter-pi --test run_lifecycle -- --nocapture
zig build --build-file zig/build.zig -Doptimize=ReleaseSafe
python3 .claude/skills/verify/scripts/pi-run-lifecycle-zig.py zig/zig-out/bin/oxap
```

Require both cases to start once and complete once. The completed case selects
`hello`. The retry case selects `recovered` and ignores the retrying
`agent_end` as a terminal. The Rust reducer also checks final-message
precedence, fallback, retry reset, malformed frames, and abort intent. It
returns the native content for subsequent conversion by the session reducer.
The Zig probe drives the CLI over stdio and checks the terminal content against
the pinned fixture. The Rust process test feeds live fixture RPC into the
run event projector and checks the exact sequence, run and session IDs, and
final text. It also checks reasoning projection and that a malformed final
tool reference produces one failure envelope. The streaming-deltas recording also runs through public Rust session
submission and Zig stdio, as does the tool-lifecycle recording. See
rust-pi-adapter.md for both. Full corpus replay follows separately.

The Rust reducer validates native message blocks against their role. A bad
block in `message_end` fails with `pi_invalid_message_end`. A bad block in a
terminal candidate fails with `pi_invalid_final_message`. The Zig probe
replays both refusals and requires one terminal failure and no completion.

Rust records each tool start by native ID and name through settlement.
Rust and the Zig probe require `pi_invalid_tool_lifecycle` for duplicate
starts and for tool updates or ends without a matching active start.
They require `pi_invalid_final_message` for unknown tool references or
mismatched names in the final message. Each refusal has exactly one
terminal event. Replay the refusals through Rust session stdio after wiring
settlement to the session.

To see it bite, swap two keys in any host-to-Pi `raw` object of a corpus
case: the test must fail with "is not canonical outbound JSON". Rename the
`"extension_ui_request"` arm in `decode_frame` so the frame falls through to
event decoding: the test must fail with "production decode gave". Restore
both and it must pass.
