# SDKs against a runtime on the retired wire

Every public SDK speaks `oxap` 0.2 and must refuse any frame on another wire,
whether it arrives as the handshake reply or later. Use this journey when an
SDK's codec, transport reader or identity constants change.

```sh
npm ci --ignore-scripts --include=dev
python3 .claude/skills/verify/scripts/sdk-retired-wire.py --output-dir /tmp/oxap-sdk-retired-<unique-name>
```

The script writes a tiny runtime that answers on `open-agent-protocol` 0.1,
either from the first reply (`handshake`) or only after a correct 0.2
handshake (`reply`). It builds a standalone consumer for the Go, TypeScript and
Python SDKs, and for the Rust SDK when `cargo` is on `PATH` (otherwise it
prints `SKIP rust`, which is not a pass for a Rust change). Each consumer
connects and lists models. It prints PASS only when the call is refused with
`open-agent-protocol 0.1, not oxap 0.2` in the error, and exits 0 only with
no failure. Pass `--python-sdk` to pick a Python 3.11 or newer interpreter.
