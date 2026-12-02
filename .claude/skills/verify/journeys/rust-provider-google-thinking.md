# Rust Google Generative AI thinking config

`oxap-provider` derives a Google `thinkingConfig` with
`google_thinking_config`, ported from `getGemini3ThinkingLevel`,
`getGoogleBudget`, `streamSimpleGoogleGenerativeAI` and the end of `buildBody`
in `zig/src/providers/google_generative_api.zig`. `build_google_body` sends it
for `StreamOptions.reasoning_effort` inside `generationConfig`, where the
Gemini API reads it; Zig writes it at the top level of the body.

Run from the repository root:

```sh
(cd rust && cargo test -p oxap-provider --test google_thinking --test google)
(cd rust && cargo clippy -p oxap-provider --all-targets --all-features -- -D warnings)
(cd rust && cargo run -p nocomment -- --check)
```

The `google_thinking` test must pass and show that:

- a Gemini 3 Flash model sends `thinkingLevel` `NONE`, `MINIMAL`, `LOW`,
  `MEDIUM` or `HIGH`, and Gemini 3 Pro only `NONE`, `LOW` or `HIGH`;
- a Gemini 2.5 model sends the default `thinkingBudget` for the level (Pro
  tops out at 32768, Flash at 24576), and `off` or another model sends none;
- caller budgets replace the defaults, and a level they omit sends no budget;
- every config carries `includeThoughts: true`, and none is sent for a model
  without reasoning, an empty level or an unknown one;
- the body carries it as `generationConfig.thinkingConfig`, never top level.

The `google` test must still pass. No provider is contacted.
