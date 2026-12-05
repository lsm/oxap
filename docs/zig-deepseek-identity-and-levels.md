# DeepSeek identity and the thinking-level mapping

Where the two DeepSeek facts live, who may change them, and what is
still not decided. Written with the change that moves both facts into one
place.

## Alignment with the Go record

This cut is the Zig side of the handoff the Go record
(`docs/go-deepseek-request-compatibility.md`, section **Zig handoff**) prescribes,
integrated by section rather than by parallel edits. Each section it names:

- **Effort mapping** — the Go record's table is `minimal/low → low`,
  `medium/high/xhigh → high`, `max/ultra → max`. Zig now sends `xhigh` as `max`
  (see [The mapping](#the-mapping)), so the two tables differ on that one row
  until the Go side follows.
- **Identity** — `usesDeepSeekWire` combines the same two signals the Go
  `IsDeepSeekModel` does, additively, and the Go record's [Identity] section states
  the same rule.
- **Host fallback** — this record keeps the host test unconditional, as the Go
  record's [Host fallback and the residual ambiguity] section does.
- **`none`/off** — not decided here and not decided in the Go record; both leave it
  to the owner.

## One table, one identity predicate

`zig/src/utils/provider_caps.zig` now holds both:

- `usesDeepSeekWire(vendor_id, base_url)` — true when the vendor id is
  literally `deepseek`, or when the host is DeepSeek's. The host check is
  the one that already existed; the vendor check is additive, so
  recognising it is not a precedence change between the two.
- `deepSeekEffort(effort)` — the level table.

Both provider files used to carry their own private `deepSeekEffort`.
Those copies were identical to each other and both were wrong in the same
way, which is exactly how a table drifts. There is now one copy, in the
module that already owns provider capability facts, and the two writers
call it. Adding a third caller cannot introduce a fourth table.

`anthropic_messages_api` did not import `provider_caps`, so this cut adds
the one line it needs, in the same commit:

    zig/build.zig, inside `anthropic_messages_api_mod` (line 798), whose `.imports` gains the `provider_caps` entry at line 818:
    .{ .name = "provider_caps", .module = provider_caps_mod },

`provider_caps_mod` is declared at line 707, above that use, so nothing
needs reordering. This is the whole of the build change, and it is here
so the cut builds on its own rather than depending on an unpublished
commit. Shared-file edits to `zig/build.zig` are coordinated; this one is
the lane's own and was not made while other lanes were mid-change.

## The mapping

| internal level | sent as |
|---|---|
| `minimal`, `low` | `low` |
| `medium`, `high` | `high` |
| `xhigh`, `max`, `ultra` | `max` |
| anything else | `high` (unchanged fallback; not decided here) |

`xhigh` is sent as `max`. The OXAP provider wire's `reasoningLevel` stops at
`xhigh` (`schema/v0.1/provider.schema.json`), so a request that crosses it
(`reasoningEffortName` in `oxap_provider_bridge.zig`) asks for `max` as
`xhigh`. Mapping `xhigh` to `high`, as an earlier cut of this record did, left
that path no level that asks DeepSeek for `max`. The TUI does not cross that
wire: it streams through `provider_protocol_bridge.zig`, which now hands a
DeepSeek or OpenCode request its level by name (`reasoningEffort`), so
`/think max` reaches this table as `max`.
`ultra` was previously unhandled and fell into a catch-all; it is now `max`
rather than a guess.

## OpenCode

`opencode-zen` and `opencode-go` serve many vendors' models through one
completions endpoint and pass `reasoning_effort` through to the backend.
Without it, a backend chooses: on `opencode-go`, DeepSeek V4.1 Flash served
by DeepSeek's own API reasoned on most replies, and served by a vLLM host
reasoned on none. `openCodeEffort` (`provider_caps.zig`) follows OpenCode's
own `variants` table (`packages/opencode/src/provider/transform.ts`, the
`@ai-sdk/openai-compatible` arm):

| model id contains | sent |
|---|---|
| `deepseek-v4` | the DeepSeek table above |
| `glm-5.2` | `high`, or `max` for `xhigh`/`max`/`ultra` |
| `deepseek-chat`, `-reasoner`, `-r1`, `-v3`, `minimax`, other `glm`, `kimi`, `k2p`, `qwen`, `big-pickle` | nothing; OpenCode offers no level |
| anything else | `low`, `medium` or `high` |

`off` sends nothing: the bridge hands an OpenCode request no level, and the
writer also checks `reasoning_enabled`. A DeepSeek request keeps its earlier
`off` → `low`. OpenCode Go accepted `reasoning_effort` of `low`,
`high`, `xhigh`, `max` and `none` on `deepseek-v4.1-flash`.

An unrecognised string keeps the **pre-existing** fallback, `high`. This
cut does not decide that case. An earlier draft of this record claimed
the unknown arm maps to nothing and that the caller would then omit the
field; that was wrong, and implementing it would have written an empty
string into `output_config.effort` and `reasoning_effort` at the two call
sites, which is an invalid value rather than an absent one. The table is
therefore scoped to the seven known non-off levels, and the unknown arm is
left exactly as it was.

What that leaves open, and is not decided here: what `off`, `none` and an
unrecognised string should mean on a vendor whose default is to think.
Both writers send the field unconditionally, so an omitted field is not
currently reachable without changing the request shape, and changing that
shape is a separate decision. It is owner-pending.

## Identity scope, and its remaining gap

The vendor check is a literal string match on the provider id. It does not
read the catalog and adds no catalog schema, so it cannot disagree with
whatever the catalog later decides. It is deliberately literal rather than
fuzzy: a prefix or substring match would let a vendor named
`deepseek-eu` inherit DeepSeek's thinking behaviour on the strength of
its name.

The gap that remains: a DeepSeek model whose vendor id is spelled with a case
difference is not recognised by the vendor test. A model that names some *other*
vendor but is served by DeepSeek **is** recognised on both wires — on Anthropic by
`thinksWhenAsked` (`anthropic_messages_api.zig:110`), which calls `usesDeepSeekWire`,
and on completions by the capability merge — because both include the host test. That is a vendor-label
question and it is separate from, and does not wait on, the catalog
question about which models a vendor is allowed to claim. The label gap
is closed by a label change; the catalog question is a schema decision
and is not made here.

## Not decided here

The explicit `none`/`off` toggle is **unresolved**. The table has no `off`
arm. `mapThinkingLevelToEffort` in the Anthropic file still maps its
`.off` arm to `"low"`, and that is untouched: deciding what `off` means
is an owner question, and neither adding an `off` mapping nor ratifying a
vendor fallback is done in this change.

The **residual collapse** is in `provider_protocol_bridge.zig`, in two arms keyed
by the request's wire:

- the **completions** arm (`reasoningEffort`) maps `.xhigh` and `.max` to
  `"high"` for every model that is not an `xhigh`-supporting one, except that a
  DeepSeek or OpenCode model now gets the level by name, so the tables in this
  record apply to it;
- the **Anthropic** arm (`thinkingEffort`, `:149`), which maps `.xhigh` and `.max`
  to `"max"` for every protocol-driven request, so a DeepSeek model there sends
  `max` for `xhigh`.

Both collapsing sites are a separate concern, belong to the level-mapping work, and
are left where they are. The Anthropic file's own `mapThinkingLevelToEffort`
(`anthropic_messages_api.zig`) is untouched too, but it only feeds the `opus-4-6`
adaptive branch, not the DeepSeek branch.

## What these controls establish

The three controls in `provider_caps` pin the identity predicate, the
seven-level mapping, and the unchanged fallback for an unmapped level. They are
source-level controls in the module that owns the facts. They are not
evidence that any endpoint accepts these values, and nothing here has been
sent to a live endpoint.
