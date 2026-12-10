# OXAP Provider Binding: Inference Envelopes Over stdio

Status: draft
Profile: `oxap.model-provider-core`
Base protocol: `oxap` version `0.2`
License: CC0-1.0 public domain dedication, or the nearest legally valid equivalent in jurisdictions that do not recognize public domain dedication.

This is the transport for
[the model provider profile](model-provider-core.md), and the sibling of
[the endpoint binding](endpoint-stdio.md) at the boundary one layer down. It
says how the profile's eighteen envelope types move over a spawned process, and
it defines the one thing the profile deliberately leaves to a binding: the
channel a caller-held credential crosses on.

Everything in the framing, correlation and exit sections is the endpoint
binding's, restated for a different envelope set rather than reinvented. The
sections that are genuinely new are **Concurrency**, **The credential
channel**, and the parts of **Ordering** that follow from a connection carrying
more than one inference.

Start this binding with `oxap serve --config server.json` and
`provider.stdio: raw`. The file may also select a raw Agent binding.

## What this binding is for

A caller that wants one vocabulary over many inference vendors, talking to a
process it spawns. The implementation holds the provider configuration and the
credentials; the caller holds the conversation.

The Rust provider hub recognizes an existing Codex CLI login when its own
store has no `openai-codex` entry. It uses `CODEX_HOME` or defaults to
`$HOME/.codex`. The import stays in memory and is read again on provider
reload and before inference. The CLI owns renewal of its login. If an imported
token expires or the provider rejects it, the hub needs a fresh token from the
CLI. On macOS, both Zig and Rust check the Keychain before the login file.
They derive the account as Codex CLI does, from the resolved Codex home path.
If the path cannot be resolved, they use it as supplied.

Configured Codex Responses models in the Rust inference runner use the public
`openai-responses` wire. The runner sends the Codex Responses body to the
catalog endpoint with the stored OAuth login and its account header when
available. It renews expired stored logins before sending and uses the account
from the renewed login. After HTTP 401 or 403, it renews a rejected stored login
and retries once with the renewed token and account. The Codex backend has no
request-level output cap, so an explicit `max_output_tokens` is refused with
`unsupported_feature`. Model discovery remains a separate step. Both stored
logins and credential grants
use the public model reference and send the Codex client `version`, read from
the CLI model cache or `version.json`, with `0.0.0` as a fallback.

The Rust hub renews an expired stored Anthropic login when discovering its
models or before starting inference on Anthropic's catalog endpoint. An
explicit credential grant or environment key takes precedence when starting an
inference. Renewal runs on the inference worker, persists the rotated login
before sending it, and settles an accepted inference with `credential_expired`
if renewal fails. An existing Linux file-backed login stays in its store.

Configured Azure deployments in the Rust inference runner are described as
`openai-responses`. The model reference uses that wire, and the request goes
to the Azure `/openai/v1/responses` endpoint with `api-key` authentication.
Deployment discovery remains outside the provider stdio binding.

On the Rust and Zig endpoints, a user turn can carry inline images alongside
text. Each image supplies `data` and `media_type`. URL images and images in
system, developer or assistant messages are refused with `unsupported_feature`.
Callers can replay assistant tool calls and send their results in user or tool
messages. The endpoint keeps the call ID and result value. When forwarding a
result as text, it uses the contents of a string directly and serializes other
values as JSON. It forwards any text or inline images in the same message as
user input after the results. An
endpoint whose provider descriptor sets `round_trips_carry: false` refuses
replayed tool calls with a `carry` before contacting the provider. A carry
on a tool result is invalid. Both endpoints report `invalid_request` during
envelope validation.

Replay of assistant `reasoning` parts differs by endpoint. Rust refuses them
with `unsupported_feature`. Zig passes them to the provider adapter as thinking
blocks, subject to the provider's carry and reasoning requirements.

The generic Chat Completions sender on both endpoints accepts only upstream
HTTP 200 as a stream. Other final HTTP statuses produce `inference.failed`
with the provider and status in the diagnostic. The diagnostic can include
detail from a complete error body of at most 8 KiB.

It is a **spawn binding**: the caller starts the process and owns its lifetime.
That is what makes a side channel possible at all, and it is why an HTTP binding
needs a different answer for credentials.

## Framing

Identical to the endpoint binding, and deliberately so — a host that has
implemented one has implemented the other.

- One JSON object per line, UTF-8, terminated by `\n`.
- The caller writes request envelopes to the implementation's **stdin**; the
  implementation writes responses and events to its **stdout**.
- **stdout carries protocol and nothing else.** Banners, logs and progress go to
  stderr.
- A line contains exactly one envelope and no literal newline.
- Lines are bounded, the implementation declares its bound, and a frame over it
  is a framing defect rather than a payload to shrink and retry.
- The five-case classification of a malformed line is the endpoint binding's,
  unchanged: framing in doubt is fatal, a declared envelope with a defect is a
  correlated error and not fatal, and an envelope with no `id` is fatal because
  nothing can carry its answer.

Every provider envelope on this binding carries
`profile: "oxap.model-provider-core"`. A binary may serve this
profile alone or compose it with agent control on one stdio pipe, as specified
by [Decision 0027](../decisions/0027-composed-stdio-profiles.md). A combined
host routes on `profile` before profile-specific decode. A caller may use only
the provider profile; the co-hosted agent profile does not change provider
envelope semantics or require the caller to initialize agent control.

## Correlation and ordering

- `in_reply_to` correlates a response to its request, as in the endpoint
  binding.
- Every event scoped to an inference carries `inference_id` on the **envelope**
  and a positive, contiguous per-inference `sequence`. No payload repeats the
  scope.
- Requests and responses consume no sequence.
- **No ordering is promised between a response and an event.** An
  implementation that begins streaming inside its create handling may write
  `inference.started` before the create response, and a caller that assumes
  otherwise deadlocks against a conformant implementation. Dispatch on
  `in_reply_to` and `inference_id`, not on arrival order.

## Concurrency

One provider profile on a connection carries **many inferences at once**. On a
composed connection, agent runs may be active concurrently with those
inferences, but they have separate scope and sequence domains.

- A caller may have any number of inferences in flight, bounded by what the
  implementation advertises.
- Events for different inferences interleave freely on the pipe. The envelope's
  `inference_id` is what separates them, which is why it is on the envelope: a
  caller routes without decoding a payload.
- Each inference has its **own** `sequence` domain, starting at 1. Sequences
  from two inferences are never compared. A caller that ordered one inference's
  events by another's counter would read a collision between numbers that were
  never in the same space.
- The profile's stream-lifecycle errors live here rather than in the profile,
  because multiplexing is this binding's concern: a request naming an
  `inference_id` the implementation does not hold is answered with a correlated
  error, and an implementation never invents an inference to carry one.

## The credential channel

The profile requires a binding that can carry a credential value out of band to
do so, and this binding can. **Tier 1 is mandatory here.** An implementation on
this binding that advertises `credential_grant: "on_envelope"` is not
conformant.

### The channel is a listening socket the implementation names

On `provider.credential.grant.request` the implementation creates a listening
endpoint, and its `provider.credential.grant.response` carries the path in
`channel` before the grant completes. The caller connects, writes the nonce, a
newline, the credential value, and closes. The implementation answers the grant
only after the value arrives.

```
→ provider.credential.grant.request   { provider_id, nonce, ttl_ms? }
← provider.credential.grant.channel   { nonce, channel }          in_reply_to
      caller connects, writes  <nonce> \n <value>  , closes
← provider.credential.grant.response  { accepted, credential_ref } in_reply_to
```

Both answers carry `in_reply_to` naming the grant request. The `nonce` is the
grant's identifier, not the frame's correlator, and a caller with two grants in
flight routes on `in_reply_to` like every other response on this binding.

A nonce already in flight is refused rather than opening a second channel for
it.

`provider.credential.grant.channel` is the one envelope this binding adds to the
profile's set, and it carries no secret.

**A unix domain socket.** The `channel` member is an opaque string the caller
passes to its platform's connect call; this binding does not define its grammar
beyond that it is what the implementation was given by the operating system.

An earlier version of this binding said "a unix socket where the platform has
them, a named pipe where it does not," implying a platform fork. The first
implementation of this section did not have to write one: unix domain sockets
are available on every target it ships, Windows included, from Windows 10 build
17063. One mechanism, one code path, every release target — where a week of
named-pipe work had been budgeted.

A binding for a platform genuinely without them would need another form. None of
the platforms this has been built against is one, so that form is not specified
here rather than guessed at.

**An implementation that cannot open the channel advertises `none`.** Where a
build cannot serve this tier, `credential_grant` is `none` and `grant_kinds` is
empty for every provider it describes — not the tier advertised and every grant
refused. A caller then reads the limit from the descriptor and declines, or
reaches that implementation over a binding whose tier it can serve, instead of
discovering the limit by being refused. It does not fall back to tier 2 here:
this binding makes `on_envelope` non-conformant outright, so on stdio a
`none` descriptor means no caller-held credential at all rather than a lesser
one. This is the descriptor
rule the profile applies to features, reaching a build's environment instead:
publish what this build can do, never what the codebase can do.

**The condition is a capability, never a platform name.** An implementation
gating this on an operating system encodes its belief about that system into
something that keeps applying after the belief stops being true — and the belief
is usually about a toolchain rather than a platform. A first implementation of
this section reported unix sockets unavailable on Windows; what was true is that
the platform has them and that implementation's standard library exposed none
for that target. The guard that says "not Windows and no unix sockets" keeps
excluding the platform after its toolchain gains support, while the guard that
asks only whether this build has a unix socket corrects itself. This binding
therefore names no platform in the condition, and neither should an
implementation.

**Not a numbered descriptor.** The obvious spawn form — inherit descriptor 3 —
has no meaning on Windows, where an extra stdio slot is an inherited handle
rather than a numbered descriptor. A binding built on numbered descriptors would
make tier 1 unachievable on a platform real implementations ship, which turns
"mandatory where the binding allows it" into a rule any cross-platform
implementer may decline. That is worse than the work.

### The channel's own rules

- **A grant that cannot be announced is refused immediately, not left
  pending.** The deadline below runs from the channel envelope, so a grant whose
  socket could not be created has no deadline at all and nothing expires it.
  That window — between an accepted request and a channel that exists — is where
  a resource leak lives, and every implementation would otherwise invent its own
  answer for it.
- **The socket is created per grant and destroyed when the grant settles**,
  whether it settled with a value, a deadline or a closed connection. It is
  never reused for a second nonce.
- **Permissions are the narrowest the platform offers** — owner-only on a unix
  socket, and the implementation creates it in a directory only the owner may
  traverse. A world-writable socket is a channel any local process can grant on.
- **The implementation accepts exactly one connection.** A second is closed
  without reading.
- **A connection whose first line is not the expected nonce is closed without
  reading further**, and no error envelope is emitted. An error there answers a
  question the sender should not get answered.
- **The value is everything after the first newline**, to the close. It is bytes,
  not JSON, and the implementation does not parse it.
- **The arrival deadline is fixed by this binding at 30 seconds**, from when the
  implementation emits the channel envelope — which is why an unannounced grant
  is refused rather than held. A caller does not choose it: a
  caller-chosen arrival deadline is a caller-chosen duration to hold a half-open
  grant.
- **The envelope stream never blocks on the channel.** An implementation whose
  reader is single-threaded must not perform a blocking accept or read, because
  a silent channel would freeze its ability to answer anything — including the
  cancel a caller reaches for when a grant hangs.
- On deadline or on a connection closed without a value, the grant is answered
  with a **refused `grant.response`** — `accepted: false` and a typed `error` —
  **the nonce is burned**, and a value arriving afterwards is discarded rather
  than bound.

A refusal is the same envelope type as an acceptance, discriminated by
`accepted`, the way `inference.create.response` is. A caller sent one request
and watches one type for its outcome. The alternative — a generic error envelope
— would make a caller watch two types for one request, and the third
alternative, letting a refusal be a channel that never arrives, makes a caller
wait out a deadline to learn something the implementation already knows, which
is the shape the close-without-write rule exists to remove.

### What the caller must not do

- Write the value to stdout, stderr, or any file it did not create for this
  purpose.
- Reuse a nonce.
- Pass the `channel` path to anything but its own connect call.

## Spawning

- The caller spawns the implementation with the environment it intends it to
  have. **This binding defines no environment variable carrying a credential**,
  and an implementation must not read one that a caller sets expecting it to be
  used as a grant — the channel above is the only grant path.
- The implementation's configuration — which providers exist, where they point,
  what credentials the operator has given it — is the operator's and arrives by
  whatever means the implementation already uses. None of it crosses this pipe.
- A caller learns what it may ask for by sending `provider.describe.request`,
  which an implementation answers at any protocol version it supports.

## What ends a connection

The endpoint binding's contract, with inferences in place of runs.

- **stdin EOF** is the close. The implementation stops accepting requests,
  settles every inference it has accepted, flushes stdout, exits **0** after
  every co-hosted profile has also completed clean shutdown.
- **SIGINT / SIGTERM** behave as EOF.
- Settling means a terminal per accepted inference. An implementation that
  cannot deliver the terminals it owes, within a bounded window, exits
  **non-zero** — the hung-up caller case, where exiting 0 would report a clean
  end for a connection missing events it was acknowledged for.
- **Every grant dies with the connection.** A granted credential is
  connection-scoped by the profile, and this is where that becomes concrete:
  process exit is the expiry, and there is no path by which a granted value
  outlives it.
- A malformed line is fatal as classified above, with one bounded diagnostic to
  stderr.
- **An implementation that cannot build its own error frame terminates.** The
  case is real rather than theoretical: a line that exhausts memory during
  decoding is reported with `resource_exhausted`, and emitting that report also
  allocates. So the rule is attempt the frame, and if building or writing it
  fails, flush whatever is already queued, write one bounded diagnostic to
  stderr and exit non-zero. **It must not retry the emission** — retrying an
  allocation that has just failed is how exhaustion becomes a spin, and the
  caller learns more from a closed connection than from a process that stops
  answering while still holding one open.

  The diagnostic must name exhaustion rather than the line. An implementation
  that reports "undecodable input" here tells the caller its frame was
  malformed, which is the same false attribution `resource_exhausted` exists to
  prevent, arriving on the one channel the caller can still read.

## What this binding does not carry

- **No session, run, turn or tool-call scope.** They have no referent here.
- **No cursor replay.** An inference is short and a dropped connection ends it;
  there is nothing to resume to. A caller that lost a connection starts a new
  inference.
- **No adapter dimension.** One spawn is one implementation.
- **Keepalives are the binding's own.** An implementation that needs one emits a
  control frame, never an envelope, and it consumes no sequence.

## The specimen request

**Optional, and a harness is much weaker without it.**

A harness that spawns an implementation and drives scripted envelopes reaches
only the frames a scripted exchange can provoke. Measured against the first
implementation: **six of the fourteen envelope types it emits.** The line is
not request against event — it is whether a **live inference** is needed. The
six are the two discovery responses, the two grant answers,
`inference.create.response`, and `error`. The eight that do are
`inference.started`, the part triple, `inference.completed`, `inference.failed`,
and the two responses that answer a request *about an inference already
running* — `inference.sync.response` carrying a mid-flight `arguments_partial`,
and `inference.cancel.response`. A harness can send those two requests; with
nothing running, it gets a refusal rather than the frame.

They live inside the implementation's emitter and are reachable only by driving
a real provider, or by temporarily printing every outbound frame, which is what
actually happened and was deleted each time.

So an implementation **may** support a specimen request: asked for one, it emits
one well-formed instance of every envelope type it would otherwise emit, **less
what it declares in `excluded`** — which today is the two grant answers, for the
reason below.

**It is a binding control frame, not an envelope**, because it asks the
implementation about itself rather than driving the protocol. It carries an
`id` and draws exactly one correlated answer, the way replay does on the
endpoint binding:

```json
{"control":"specimen","id":"s1"}
```

```json
{"control":"specimen.accepted","id":"s1",
 "types":["inference.started","inference.part.started","..."],
 "excluded":["provider.credential.grant.channel","provider.credential.grant.response"]}
{"control":"specimen.error","id":"s1","code":"unsupported","message":"..."}
```

After `specimen.accepted`, one instance of each type in `types` follows as
ordinary envelope lines, in the order listed, and the stream then continues as
before. The accepted frame's `types` list gives the exact count. If an inference
is active, the implementation instead answers with one `specimen.error` with
code `inference_active`, so inference events cannot interrupt the specimen
sequence.

**`types` predicts the stream and must list only what specimens will follow
for.** That is what makes the affordance worth having: a harness knows how many
frames to expect and which, so a stall, a refusal and a completed run are three
distinguishable outcomes rather than one silence. An implementation that emitted
specimens with no accepted frame would leave a harness unable to tell any of
them apart — and one that listed a type it will not emit a specimen for would
reintroduce the same ambiguity through the list meant to remove it.

**`excluded` names what the implementation supports and deliberately does not
specimen**, which today is only the grant envelopes. Without it a harness cannot
tell "this implementation does not support tool-call parts" from "it supports
them and the specimen is withheld," and those are different conformance answers.
A harness counts `types` and reports `excluded` as **covered by declaration
rather than by specimen** — the same distinction as conformance against
compatibility, one level down.
- Each specimen is a real frame from the implementation's own emitter, not a
  literal an author wrote out. A specimen that does not come from the code that
  would emit it in earnest tests the specimen writer.
- **The grant answers are excluded** — `provider.credential.grant.channel` and
  `provider.credential.grant.response`. Not because they cannot be traced: on
  this binding tier 1 is mandatory, so the exchange carries a nonce, a channel
  and a reference and no secret, and a harness can drive a real one. They are
  excluded because a **specimen** of either fabricates an exchange that did not
  happen — a channel path nothing is listening on, and a `credential_ref`
  naming a credential the implementation does not hold. A harness that could not
  tell a specimen reference from a real one would be one confusion away from
  using it. They appear in `excluded`, never in `types`.

  `provider.credential.grant.request` is not in either list because the caller
  sends it and the implementation never emits it. `types` and `excluded`
  partition what an implementation *emits*.
- A specimen run settles nothing and allocates nothing. No inference exists
  afterwards.

**Why this is a conformance affordance and not a debugging hack.** Without it,
"which frames did the harness reach" is answered by the implementation author's
say-so. With it, a harness answers it by construction: the implementation
declares what it emits, the harness demands one of each, and the validator
judges them. That exposes the live-inference envelopes a scripted exchange
would otherwise miss.

## Conformance

An implementation claiming this binding:

1. Emits nothing but envelopes and control frames on stdout.
2. Classifies a malformed line by the five cases and is fatal only for the two
   that warrant it.
3. Carries `inference_id` on the envelope of every scoped frame and in no
   payload.
4. Keeps a separate contiguous `sequence` per inference.
5. Advertises `credential_grant` as `none` or `out_of_band`, never
   `on_envelope`.
6. If it advertises `out_of_band`: creates a per-grant socket with
   owner-only permissions, accepts one connection, enforces the 30-second
   deadline, burns the nonce, and destroys the socket when the grant settles.
7. If it publishes `expires_at_ms`: refuses that `credential_ref` past it with
   `credential_expired`, and discards the value at that moment.
8. Never blocks its envelope reader on the credential channel.
9. Settles every accepted inference before exiting 0.
10. If it supports a specimen request: answers it with one correlated
   `specimen.accepted` whose `types` are exactly the specimens that follow and
   whose `excluded` names what it supports but withholds, then emits one
   instance of each type in that order, each from its own emitter, allocating
   nothing. An implementation that does not support it answers `specimen.error`,
   because an unanswered control frame is indistinguishable from a stall.

**Rule 7 is the one a harness can drive cheaply, and should.** Grant with a
short `ttl_ms`, wait past it, send `inference.create` naming the reference, and
require a refusal. It needs no credential worth protecting, no upstream, and no
provider — a static value and a local socket are enough — and it separates an
implementation that publishes an expiry from one that applies it. That
distinction is invisible in every other exchange, because a grant that is
honoured and a grant that is expired-but-still-honoured produce identical
frames.

The discard half is not observable from outside and is not checkable this way,
so it is carried by implementers rather than by a harness — which is exactly
when its justification has to stand without help. It does: an implementation
that refuses the reference while the plaintext waits in a table keyed by it has
held a secret past the lifetime it itself published.

## Open questions

**How representative is the specimen coverage gap?** Zig and Rust both
implement the request behind an opt-in. The counts above describe the reference
endpoint. Other implementations may emit a different set of envelope types.

**The 30-second deadline is a number nobody has measured.** It is long enough
for a caller to read a path and connect, and short enough that a hung grant does
not hold a socket for a session. Both halves are guesses.

**One implementation has built the channel and nothing has driven it end to end
over a spawn.** The socket round trip is proved — listen, connect, write
`<nonce>\n<value>`, accept, read — and the grant is answered only after the
value arrives, with the nonce burned however it settles. What has not happened
is a caller spawning an implementation and granting across the pipe, which is
the thing this binding exists for. Until then the socket rules above remain the
likeliest place to be wrong, being the only part with no prior art in this
repository.
