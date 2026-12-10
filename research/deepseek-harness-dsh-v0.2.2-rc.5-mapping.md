# DeepSeek Harness dsh-v0.2.2-rc.5 mapping

This release-candidate pin extends the [rc.2 ledger](deepseek-harness-dsh-v0.2.2-rc.2-mapping.md). The upstream tag `dsh-v0.2.2-rc.5` resolves to commit `9c2670d3bce5275e0d1610272958121af87787bb` and tree `6ec0fcdcaf38bdf8ffa6675e30b036dc104a1ece` in https://github.com/deepseek-ai/deepseek-harness.

A source diff against rc.2 found no changes in the SDK protocol and server, agent and session sources, user-question types or minimal SDK bundle configuration. Their pinned source blobs are listed in the rc.2 ledger. The LLM error vocabulary adds `CONTENT_REFUSED` in `packages/llm/llm/src/error.ts`; this release's live refusal behavior is not verified. The other changes in those compared directories are package version updates.

The corpus carries rc.2's fixtures forward with the new OAP capability revision. Individual cases retain their original provenance. The manifest identifies the source reviewed for the current pin and `corpus_from` records the carried corpus. No live process, credentials, model, or end-to-end interaction was used for this comparison.

## Reopen through `session/resume`

`session/resume {sessionId}`, recorded in the [v0.2.1-rc.2 ledger](deepseek-harness-dsh-v0.2.1-rc.2-mapping.md#sessionresume-is-a-new-request), is now how all three trees reopen. After `initialize`, a reopen sends it with the bound native session id, and only a successful answer opens the session, reported recovered. A missing or already-open session is refused as `unsatisfiable`, and the runtime is stopped. `session/prompt` creates a session under the id the client supplies, so each fresh open mints a native id of its own (32 random hex characters) instead of reusing the OAP session id. `session/prompt` and the `deepseek://sessions/` link carry that native id. The OAP id stays the logical one. `session.open.reopen` is advertised `native`, and the capability revision moves from `oap-v3` to `oap-v4`. A model switch on a recovered session resumes the same native session in the new runtime. OAP runs and journal cursors remain process-local; only the conversation is restored.

## Inline image input

The Zig, Go, and Rust hubs translate inline OAP image parts to dsh prompt blocks with `type: "image"`, `data` and `mimeType`. The SDK stores the bytes as an attachment before enqueueing the message. The adapter descriptor offers `content.image` for the configured Flash model and its [documented aliases](https://api-docs.deepseek.com/quick_start/pricing/). Prompt admission uses the session's current model, including after a switch.

## Run selection probe

The published `@deepseek-ai/dsh@0.2.2-rc.5` npm archive matched SHA-512
integrity `sha512-cNbp12tLYLUTXaVli7zwwMjzmmEVCD1PRldg4oKtXM4+lFYckcaliMS2PU/FoThB4iAN/fKOSID0nrtRZU4Gjw==`.
Its `sdk` profile answered `initialize` as `deepseek-harness-sdk-runtime`
version `0.0.1`. The four tool and skill list methods tested
(`tools/list`, `skills/list` and their `session/` variants) all returned
unknown-method errors.

`session/query` rejected extra selection fields. `session/prompt` admitted
a prompt carrying an empty `toolChoice.allowed` and an exclusion of the
bundled `office` skill. Its request header still listed the same 30 tools
as a baseline prompt in a separate fresh session. Both turns emitted the
same skill reminder, including `office`, and ended with `MISSING_CREDENTIAL`
before a provider call. These run events expose preparation for that turn.
The [pinned SDK handler](https://github.com/deepseek-ai/deepseek-harness/blob/9c2670d3bce5275e0d1610272958121af87787bb/packages/sdk/server/src/server.ts)
uses only the session id and content blocks to enqueue `session/prompt`.
The `--patch` profile overlay configures the process at startup. The probe
found neither a pre-run catalog nor a per-run switch to expose under
[design step 14](../docs/design/session-tools-and-skills.md#pull-requests-in-order).

The [replay](deepseek-run-selection-probe.py) passed on macOS arm64 with
Node 26. The runtime exited 0 after `shutdown`. Linux and live model
execution were outside the probe.
