# Model provider profile

Decisions 0016, 0030 and 0061: the `model-provider-core` profile, judged by
`go/validation/provider.go`, `zig/src/validation/provider_semantic.zig` and
`rust/validation/src/provider.rs` against the provider corpus in
`fixtures/provider/`. Format: [README](README.md).

Decision 0016 deferred the profile's schemas and validator rules, and
[Decision 0061](../../decisions/0061-the-provider-profiles-validator-rules-and-schemas.md)
settles them: it adopts the draft's six semantic rules with the codes both
trees raise, and makes the provider schemas on `main` normative. Each row was
an open item, OPEN-0016-1 to 0016-7 in
[`research/validator-divergences.md`](../../research/validator-divergences.md#model-provider-profile-0016-0030),
and its lines are 0061's. All three trees judge every row below alike. The later shared usage range and
spelling rules from Decision 0065 are registered once for both profiles in
[the core register](0001-core.md#0065-exact-usage-count-values-and-spellings);
their incomplete implementation is recorded there.

| id | rule | lines | code | Go | Zig | Rust |
| --- | --- | --- | --- | --- | --- | --- |
| `0061#a-streamed-terminal-is-the-assembly-of-its-ended-parts-open-0016-1/1` | A streamed `inference.completed.message` MUST be the assembly of its ended parts in `part_index` order, `part.ended` overriding its deltas; a trace with no parts is outside the rule. | L27–31 | `terminal_not_assembly` | `assemblyDefect`, `partMismatch` | `Machine.close`, `assemblyDefect` | `provider.rs:assembly_defect`<br>`provider.rs:part_mismatch` |
| `0061#a-credential-in-headers-is-refused-by-name-and-by-value-open-0016-2/1` | A call's or a descriptor's `headers` MUST NOT carry `Authorization`, `Proxy-Authorization`, `X-Api-Key` or `Api-Key` in any case, nor a value beginning `Bearer ` in any case after leading spaces and tabs. | L35–41 | `credential_in_headers` | `credentialHeaders` | `Machine.credentialHeaders` | `provider.rs:credential_headers` |
| `0061#a-trace-never-carries-a-granted-credential-open-0016-3/1` | A trace MUST NOT carry a `provider.credential.grant.request` with a `value`; that envelope is judged no further. | L45–49 | `credential_in_trace` | `Validate` | `Machine.apply` | `provider.rs:validate` |
| `0061#each-inference-has-its-own-contiguous-sequence-open-0016-4/1` | Every event scoped to one inference MUST carry a `sequence` in that inference's domain, opening at 1, contiguous, never repeating or going back. | L53–57 | `sequence_gap`, `sequence_regression` | `Validate` | `Machine.apply` | `provider.rs:validate` |
| `0061#nothing-follows-an-inferences-terminal-open-0016-5/1` | No event scoped to an inference MAY follow its `inference.completed` or `inference.failed`, a second terminal included. | L61–63 | `event_after_terminal` | `Validate` | `Machine.apply` | `provider.rs:validate` |
| `0061#a-refusal-allocates-no-inference-open-0016-6/1` | A refused `inference.create.response` MUST NOT carry an `inference_id`. | L67–70 | `schema_invalid` | schema | schema | schema |
| `0061#the-provider-schemas-on-main-are-normative-open-0016-7/1` | Every provider frame MUST satisfy `provider-envelope.schema.json` and the schemas it references. | L74–79 | `schema_invalid` | schema | schema | schema |
| `0075#provider-usage-frames/1` | Provider usage frames MUST satisfy the request, response, meter and freshness constraints. | L13–17 | `schema_invalid` | schema | schema | schema |
