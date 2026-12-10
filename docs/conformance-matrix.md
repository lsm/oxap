# Conformance matrix: Zig, Go and Rust

What each tree implements of the protocol, as of `main` at `59880e0ab2`
(2026-10-19). **done** means implemented and judged by a shared check in CI;
**partial** means implemented in part, or implemented but not proven by a
shared check; **missing** means absent. The spec is the arbiter
([Decision 0032](../decisions/0032-go-and-zig-are-peers.md),
[Decision 0052](../decisions/0052-rust-is-the-third-peer.md)); this page
records where each tree stands against it. Rule-level validator coverage is in
[validation-coverage.md](validation-coverage.md).

## Matrix

| Spec item | Zig | Go | Rust |
| --- | --- | --- | --- |
| Envelope and payload types, agent profile | done | done | done |
| Envelope and payload types, provider profile | done | partial: validator only, no runtime | partial: SDK client types only |
| Validator: decode phase | partial: #1257 open | done | done |
| Validator: schema phase | done | done | done |
| Validator: agent semantic rules (77 codes) | partial: 62 codes; 9 in open PRs; 87 fixtures excused | done | missing |
| Validator: provider-profile rules | done | done | missing |
| Pack loading (20 codes) | partial: 5; #1261 adds 10 | done | missing |
| Harness catalog and pins | done | done | done: `oxap-harness` reads the catalog and runs every catalog drift rule (#1442) |
| Adapters: acp, claude, codex, deepseek, hermes, opencode, pi | done (shared corpora) | done (shared corpora) | missing |
| Adapter: copilot | done | done: `go/adapter/copilot`, replaying its corpus | done: `oxap-adapter-copilot`, replaying the same corpus and served by `oxap-rust-hub` |
| Memory reference adapter | done | done | done: `oxap_adapter::memory`, which `oxap-rust-hub serve agent` serves through every `goxap conformance` check and the memory parity fixture |
| Hub, stdio | done | done | done |
| Hub, HTTP and SSE | done | done | partial: the gates, the read-only routes, tools, models, open with its held subscription, submit, resolve, cancel with task cancel, task output, settings, close, SSE events, transcript, the work routes and shutdown; `oxap-rust-hub serve --addr` serves them on a loopback allowlist; `TestHubHTTPAnswersGoxapAndRustTheSame` holds 36 requests to goxap's answers; SIGINT and SIGTERM map as in Go |
| `serve agent` endpoint | done | done | done: `oxap_serve::endpoint`, served by `oxap-rust-hub serve agent`, passes every `goxap conformance` check in CI and maps SIGINT and SIGTERM as Go does |
| Conformance runner | partial: asks no `session.list` | done | done: `oxap_conformance::run`, which CI drives against both `oxap-rust-hub serve agent` and `goxap serve agent` |
| Binding and run stores | done | done | done: `oxap-binding`'s file and memory session histories and run store (#1473); the hub records opens, closes and refusals (#1489) |
| `transcript.load` (Decision 0051) | done | partial: hub route pending | partial: the stdio op and the HTTP route; no Rust adapter has a reader yet |
| Shutdown (Decision 0050) | partial: signals and restart recovery pending | partial: same | partial: the stdio op, `POST /shutdown`, the endpoint's request and its signals, the stdio and HTTP hubs' signals; restart recovery pending |
| Client SDK | n/a (oxap is the runtime) | done | done (delegates to oxap) |
| Agent loop and provider runtime | done | done | partial: `oxap-rust-hub serve provider --stdio` serves `inference.create` through `oxap-inference-serve`, held to the Go runner's traces in CI, `provider.describe` and `provider.models.list` over environment and stored credentials, held to oxap's answers by `TestRustHubCatalogMatchesOxap`, and `inference.cancel` and `inference.sync`, held to oxap's by `TestInferenceCancelAndSyncMatchBetweenOxapAndRustHub`. Builds with the secure socket backend serve out-of-band credential grants. The agent loop remains partial |

Totals over the 19 rows that apply to all three trees (the SDK row does not
apply to Zig): Zig 14 done, 5 partial, 0 missing; Go 16 done, 3 partial, 0
missing; Rust 10 done, 5 partial, 4 missing.

## What proves alignment today

| Shared check | Zig | Go | Rust |
| --- | --- | --- | --- |
| `fixtures/manifest.json`, 785 traces | gates judge 669; skip codes not yet implemented | all 785, exact codes | 68 decode and schema traces only |
| Adapter corpora, byte for byte | yes | yes | no |
| Hub differential (`goxap` vs `oxap` stdio) | yes | yes | yes, against `oxap-rust-hub`, every scenario |
| HTTP hub differential (`goxap serve --addr` vs Rust) | no | yes | yes, `TestHubHTTPAnswersGoxapAndRustTheSame` against `oxap-rust-hub serve --addr` |
| Served backend parity (`TestBackendsMatchOxap`) | yes | yes | partial: `TestBackendsMatchRustHub` holds `oxap-rust-hub serve agent` to goxap on the memory, acp, claude, deepseek, codex, copilot and hermes fixtures; Pi's two-open-calls fixture also includes Rust. OpenCode runs on all three hubs in the harness delivery journey |

The Zig semantic gate skips any code Zig has not implemented, so a green Zig
gate does not mean Zig agrees with Go on every trace. No check compares all
three validators trace by trace.

## Gaps, highest leverage first

Correctness and proof before features, smallest verifiable slice first.

1. **No check compares the three validators.** One CI job runs each tree's
   validator over the manifest and fails on any fixture where their codes
   differ, with a per-tree known-gap list instead of silent skips. Every later
   gap then shows up as a diff, not as an absence.
2. **The Zig gate hides unimplemented codes.** Make it strict: list each
   not-yet-judged fixture as a known gap, as `partial_code_gaps` already does
   for two codes.
3. **Rust has no semantic validator.** It judges 68 of 785 traces. Port the
   semantic phase in slices, each clearing a group of manifest fixtures.
4. **Zig's capture-position rules.** 87 excused fixtures for
   `session_state_mismatch` and `scope_mismatch`.
5. **Decision 0050 is unfinished in both trees**, and no validator judges it.
6. **Rust ports beyond the validator.** The harness catalog, memory adapter,
   stdio hub, endpoint and conformance runner are done, in Decision 0052's
   order; what is left is each harness adapter against the shared corpora and
   the agent loop.

## Owners

| Gap | Owner |
| --- | --- |
| 1, 2, 4 | OXAP zigzag |
| 3, 6 | OXAP rust |
| 5, and validator gaps 2, 5, 8, 10, 12 of validation-coverage.md | OXAP dev |
| Zig decode and pack loading (#1257, #1261), TUI quit (#1262) | OXAP TUI |
