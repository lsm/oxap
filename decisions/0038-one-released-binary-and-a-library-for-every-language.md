# Decision 0038: One Released Binary, and a Library for Every Language

Status: accepted 2026-09-26 (policy decision; its work is tracked in #364 and #384); amended 2026-09-28 on its parity section by #417, which compares the trees by parsed JSON; amended 2026-11-30 on its Rust row by [Decision 0052](0052-rust-is-the-third-peer.md), which ports all of Go to Rust
Date: 2026-09-26
Protocol: `open-agent-protocol` version `0.1`
Profiles: neither; this record governs what ships and what each language gets,
not the wire
Amends: [Decision 0032](0032-go-and-zig-are-peers.md), whose Go tree stays
first-class and permanent as libraries while its command becomes an internal
tool; [Decision 0019](0019-one-binary.md), whose `conformance/` becomes product
work and whose open question on whether `serve/` survives is answered; and
[the CLI draft](../drafts/cli.md), whose second binary is not released and
whose hub becomes an `oapx` verb too
Follows: [Decision 0019](0019-one-binary.md)'s "One binary ships, and it is
`oapx`", which 0032 left standing

## Context

Decision 0019 decided that one binary ships, `oapx`, with the validator inside
it. Decision 0032 made the Go tree permanent and named its binary `goap`, and
`drafts/cli.md` then described two binaries sharing one verb set. Only `oapx` has
ever been released: `release-binaries.yml` builds it for every platform, and
`goap` exists only as `go run ./go/cmd/goap`. The two-binary framing sends a user
looking for a download that does not exist, and holds the Go tree to command-line
parity — flags, exit codes, configuration defaults — that serves no user.

Splitting the TUI out of `oapx` so that the two binaries match would leave three
things to ship and explain rather than two.

Go has two libraries for one protocol. `go/` holds the protocol, the validator,
the harness adapters and the hub. `sdk/go` is a thin client in its own module,
package `makai`, that starts `oapx serve agent,provider --stdio` and carries its
own copies of the wire types; its 31 files are the whole of the zero-comment
allowlist. The four SDKs — TypeScript, Python, Go and Rust — are all thin clients
of `oapx` today, whatever their users expect.

## Decisions

### `oapx` is the only released binary

It carries the TUI, its own agent loop, the providers and login, the harness
backends, and the tools another implementation needs to prove itself: `validate`
and `conformance`. `oapx conformance` does not exist yet, and `oapx validate`
lacks the extension packs and tolerant mode `goap validate` has.
Both are now product work. That reverses 0019's view that `conformance/` "moves
only if someone wants it in the product": every other language wants it.

### `goap` is an internal tool

The Go command stays in the repository because CI runs it: `goap check` guards
the catalog, ledgers and fixtures, `goap conformance` is the conformance runner
until `oapx` has one, the parity tests drive `goap serve agent`, and
`clients/ts`'s tests run `goap hub`. It is built from source, never released, and
not documented as something a user installs. Its verbs keep the meanings
`drafts/cli.md` gives them, and nothing binds its command line to match `oapx`'s.

### Parity is protocol behaviour, not the command line

Between the trees, parity is what crosses the wire: traces, the data a backend
writes to its child, the answers an endpoint gives. Verbs, flags, exit codes,
output formats and configuration defaults are `oapx`'s alone, and a difference
there is not a divergence either tree records.

That data is compared as **parsed JSON**, not as bytes. An exact byte
comparison stays only where a harness's ledger records that the harness reads
those bytes, and each such case is named in the test that keeps it. The reason
is [Decision 0032](0032-go-and-zig-are-peers.md): a Go runtime quirk is not
protocol behaviour until a decision says so. Byte equality made Zig copy
`encoding/json`'s encoder — #319 and #330 made `zig/src/json/writer.zig`
escape `<`, `>`, `&`, U+2028 and U+2029 in everything it writes, provider
requests included, where no decision required it. Each escaped character
becomes six bytes, in prompts and tool output full of code, and an encoder
quirk is not a protocol. The same reasoning decides the one place bytes *are*
normative: a ledger that records a harness reading them is evidence, and a
Go habit is not.

At this amendment no ledger records that, at any pin: the two that discuss
byte-exactness say the opposite — a gate "must be structural, never
byte-exact" — and no pinned harness is recorded parsing the raw text of what
an adapter writes. **The byte-exact set is therefore empty**, and a case that
earns byte equality is named in this record and in the test that keeps it,
when there is one. What the suite does about it is implementation, and the
rule above is what it implements.

### Each language gets a library, in one of two shapes

The shape follows what the language's users ship.

| Language | Shape | Where the work runs |
| --- | --- | --- |
| TypeScript, Python | thin | `oapx`, which the SDK starts and speaks OAP to |
| Go | native | natively; `oapx` for the agent loop and providers until Go has its own |
| Rust | native, grown from `sdk/rust` | `oapx` until each piece is ported |
| Java | native, when someone needs it | the same path |

TypeScript and Python users are used to a compiled engine inside a package, and a
thin SDK gives them one implementation of the hard parts — providers, login,
harness adapters, tools — rather than one per language. Talking to it over stdio
costs little beside model latency. Go, Rust and Java users expect one
self-contained program: easy cross-compiling, no child process to manage, nothing
extra for a security review. For them a spawned binary is an obstacle.

A native library covers at least the protocol types, the validator, a client, an
agent loop and providers. What it does not do natively yet it delegates to `oapx`
through the same API, or reports `unavailable`; it never approximates, as 0032
already requires. The TUI stays `oapx`'s.

### A library proves itself against the shared kit, not against Zig

The kit is the schemas, `fixtures/manifest.json`, the adapter corpora and the
conformance runner. A native library runs the fixtures through its validator,
replays the corpora through any adapter it carries, and passes the runner as an
endpoint. None of it depends on Go or Zig source, and the runner ships in `oapx`,
so implementing OAP in a new language never needs another language's toolchain.

### Go goes first

`sdk/go` merges into the main Go module as a package built on the shared
`protocol` types. It keeps its public API — `Agent`, `Provider`, `Auth`, `Models`
— and delegates the agent loop and providers to `oapx` until Go has native ones.
The `sdk/go` module is removed outright, since nothing outside this repository
uses any SDK, and the zero-comment allowlist goes with it. A Go agent loop and provider runtime are
what remain before Go is native in the sense above. Rust follows from `sdk/rust`;
Java waits for a user.

### The hub is in both trees

The hub is `go/serve` and its bindings, reached today through `goap hub`. It stays
a Go library, so a Go program can drive every harness natively in its own
process, and `oapx` gains it as `oapx hub`, so the product serves many sessions and
reconnecting clients too. The two are held to one wire, written down in
[`drafts/agent-service.md`](../drafts/agent-service.md) and checked by a differential test. Until
`oapx hub` lands, `clients/ts`'s tests build `goap hub` from source. That answers
0019's open question on whether `serve/` survives: it does, and it ports.

## Consequences

- `release-binaries.yml` does not change; it already builds only `oapx`.
- `drafts/cli.md` keeps its verb meanings. Its `goap` column describes a
  repository tool, and a rule it states for both binaries binds `oapx` alone.
- When this record is accepted, 0032's status line records the amendment: its Go
  binary is an internal tool, and its libraries stay first-class and permanent.
- The work this record creates, in order: `oapx conformance` and a complete
  `oapx validate`; the `sdk/go` merge; a Go agent loop and provider runtime; Rust
  from `sdk/rust`.
- The README's `goap` sections become instructions for repository tooling, and
  install instructions name `oapx` alone.

## What this decision does not admit

- A released `goap`, or any second released binary.
- Splitting the TUI out of `oapx`.
- A native library approximating what it has not implemented.
- A conformance kit that needs Go or Zig installed to run.
