# What the parity job is for

The parity job drives the same requests through the Zig, Go and Rust
endpoints where their adapter support overlaps. When they disagree, a
decision, a draft or a corpus decides (Decision 0032).

`goxap check` already covers the fixtures, the schemas and the reference
adapter, and the per-harness corpora already cover each adapter's native wire
against recorded frames. So the job is not "does each tree work". It is the
narrower question those cannot answer: **given the same request, do the
endpoints emit the same answer, in the same order, with the same refusals?**

## What it catches, and what covers it instead

| divergence | caught by | not by |
| --- | --- | --- |
| a payload the two trees decode into different values | the content diff, per envelope | the ordered diff, which sees order |
| an answer one tree refuses and the other admits | the content diff | — |
| **the order of a run's events** | `runOrderDifference` within `TestBackendsMatchOxap`, since #475 | anything in the corpus or the unit tests |
| a refusal's code, reason or detail that differs | the content diff | — |
| **what each tree writes to the harness** | the child diff (`childLineDifference`) and, for `opencode`, the fake server's transcript | nothing — a tree can serve identical envelopes while driving its child differently, and only a second tree shows that |
| a **contested settlement** — several calls open at once, and the order the tree closes them in | the ordered comparison, and `pi-two-open-calls` is the fixture | nothing else: the `memory` run has two interactions but opens them one after the other, so a terminal event sweeping several open calls needs a backend without that ceiling |

One row in that table cannot be placed by the rule below it, and the note says so rather than bending the rule: comparing what a tree writes to its harness needs two trees, so there is nowhere cheaper for it to live. Everything else a divergence can be is covered cheaper elsewhere, and the
parity job is deliberately not where it is duplicated: the fixtures are the
oracle for the wire, the corpora are the oracle for each harness, and the
per-adapter tests are the oracle for each adapter's own error handling. If a
divergence is reproducible without a second tree, it belongs in one of those
and the fix is cheaper there.

## What each fixture is for

| fixture | the divergence it is the last check on |
| --- | --- |
| `acp`, `claude`, `codex`, `copilot`, `deepseek`, `hermes`, `opencode`, `pi` | that tree's adapter translates this harness's frames the same way the other tree's does |
| `deepseek-switch` | a session model change restarts the adapter process and subsequent output reflects the change |
| `pi-two-open-calls` | that two calls open **at once** are closed in the same order in both trees — the contested settlement, the one case `memory` structurally cannot reach |
| `memory` | that a whole run's event stream — from the permission gate through the tool call and the input gate to the terminal, both interactions in sequence — comes out identical and in the same order |

The harness fixtures share one shape: a fixed `scenario.jsonl`, a
`registry.json` naming the adapter, and a `child.sh` that answers
deterministically. (`opencode` has no `child.sh` and answers the in-test fake
HTTP server the harness starts for it when its registry carries `@URL@`.) A
fixture's directory name is the backend it serves, unless it carries a
`backend` file naming one: `pi-two-open-calls` serves `pi`, and the directory
name is free to say what the fixture is *for*.

**Every fixture that submits streams that run's envelopes**, so the ordered
comparison has always had runs to walk — #475 caught the `pi` fixture announcing
`run.status.updated{status:cancelling}` and then answering, where oxap answers
and then announces. What subscribes is the submit handler
(`go/serve/serveendpoint`), not the session-open `subscribe` member: `memory` is
the only fixture that asks for it, and asking is not what makes the run
visible.

What `memory` adds is the only run long enough to be worth reading as a stream,
and the only one with **two** interactions in it — `permission-2` and
`input-3`, both resolved against `run-1`, where every other fixture resolves at
most one per run. They open one after the other, not together:
`resolvePermission` ends in `requestInput`, and both adapters hold a single
pending interaction, so the second cannot open before the first closes. What the
ordered comparison reads there is therefore the sequence, not a contested
settlement. Its script is in-process, with no child process mediating the
exchange. It is not, however, identical in both trees by
construction: `go/adapter/memory.go` and `zig/src/adapter/memory/adapter.zig` are
separate implementations, which is why the comparison scrubs `id` and every
`*_ms` member before it compares anything.

**`pi-two-open-calls` is the contested settlement `memory` cannot be.** The
memory backend holds one pending interaction, so no memory fixture can open two;
`pi` has no such ceiling, and its script can start a second tool call while the
first is still running. The scenario therefore drives one `pi` run in which
`read a` and `read b` both start and **neither** finishes — so when the run
settles, two calls are open at once and each tree has to close them in the same
order. It is the case #433 asked for, and it is the one the ordered comparison
exists to catch: in both trees the run emits `action.call.requested`/`started`
for both calls, a `progress` for `a`, and then `action.call.failed` for `a`
followed by `action.call.failed` for `b` as the settlement sweeps them. The
sweep order is read out of `settleRun` (`go/adapter/pi/session.go`), which sorts
the open children by `order`, and out of its Zig counterpart; sorting that sweep
the other way round makes this fixture fail, which is what makes it worth having.

**The served backend tests compare content, run order and child messages.**
`TestBackendsMatchOxap` uses a single Go exchange per fixture and compares
it with Zig and, when available, Rust. For Codex, Zig advertises native
steering under its own `-steer` capability revision. The parity comparison
expects the cataloged Zig revision and native feature. It also expects Zig
to refuse an idle steer with `invalid_steer_target` and `no_active_run`.
The other envelope fields, run order, and native traffic are compared directly. The three-way fixtures are `acp`,
`claude`, `codex`, `deepseek`, `deepseek-switch`, `hermes`, `memory`,
`opencode` and `pi-two-open-calls`. Rust Pi's capability response describes the supported
subset under a separate revision. The settlement order and native requests
are compared directly. The separate Pi cancellation fixture compares Go and Zig.
OpenCode compares the prompt, ordered run events, reply, usage and native HTTP
transcript. Rust advertises a subset at its own revision and does not project
the native transcript cursor or settlement watermarks into session state. The
comparison maps generated run, prompt and assistant message IDs, keeping each
event linked to the admitted run and the native prompt linked to its receipt.
`copilot` is covered
by the Go and Rust job's `TestBackendsMatchRustHub`.
`TestMemoryBackendMatchesOxap` compares the memory backend's output as a
*sorted* set, so it is order-blind by construction: it answers "do the two
trees emit the same envelopes", not "in what order". The order claim belongs to
the fixture, not to the backend test.

**The provider profile has its own test.** `TestInferenceTracesMatchOxap`
(`go/internal/inferenceserve`) serves one `inference.create.request` from
the raw Provider binding of `oxap serve --config` and from the Go `Runner` against the same loopback
provider, model discovery included, for five turns: text, reasoning then
text, text then a tool call, two tool calls, and a provider that refuses the
key. It compares the two traces as parsed
JSON in order, normalising only envelope ids, timestamps and the inference id,
never `sequence`.

## What it is not for

- **It is not conformance.** A tree can agree with the other tree and both be
  wrong; that is what `goxap validate` and the conformance corpus are for.
- **It is not the harness's coverage.** A harness whose adapter agrees with
  the other adapter may still be driven wrongly; the corpora record the real
  wire and the per-adapter tests drive the adapter.
- **It is not a race detector** — one deterministic script per fixture, run
  once, cannot schedule a race. But a parity flake that *recurs* is race
  evidence, and this repository's own history is the proof rather than the
  counterexample: `pi`'s cancel divergence was found by running this job (the
  scenario's flake, recorded five times on #10, became #463), and #475's
  ordering divergence surfaced the moment the comparison ran with the sort
  removed. A test that can schedule the race is where it gets fixed; finding it
  is what this job is for. `pi-parity-repeat` is the same instinct in CI.

## Running it

```sh
zig build --build-file zig/build.zig install --prefix /tmp/oxap
cargo build --locked --manifest-path rust/Cargo.toml -p oxap-serve --bin oxap-rust-hub
OXAP_ZIG_BIN=/tmp/oxap/bin/oxap OXAP_RUST_HUB_BIN="$PWD/rust/target/debug/oxap-rust-hub" \
  bash .claude/skills/verify/scripts/backend-parity.sh
OXAP_ZIG_BIN=/tmp/oxap/bin/oxap go test ./go/cmd/goxap/ \
  -run TestMemoryBackendMatchesOxap
OXAP_ZIG_BIN=/tmp/oxap/bin/oxap go test ./go/internal/inferenceserve/ \
  -run TestInferenceTracesMatchOxap
```

Without `OXAP_ZIG_BIN` the tests skip. `TestBackendsMatchOxap` can also run
with Zig and Go alone. The verifier requires both binaries and a passing Rust
comparison for each three-way fixture. CI covers these tests in three jobs:
`backend-parity` for the fixtures and the provider traces, `memory-conformance` for the memory
backend, and `pi-parity-repeat`, which runs the `pi` fixture twenty times
because that scenario must not depend on goroutine scheduling. It selects that
one fixture by its directory name, which is what a subtest is called, so
`pi-two-open-calls` is not swept into it.

## When it fails

The job reports a difference; it does not say which tree is right. The order
is: the corpus for the harness if there is one, then the decision or draft
that covers the case, and only then a judgement about the code. Fixing the
side the record disagrees with is the whole point of the rule in Decision
0032, and a divergence nobody can settle with a record is a decision that has
not been written yet.
