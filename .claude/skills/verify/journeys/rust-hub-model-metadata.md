# Model metadata from the shared cache

The Rust provider hub uses the shared models.dev cache to publish `cost`,
`family`, `release_date`, and `lifecycle`. The upstream provider's own listing
still determines which models are offered.

Run from the repository root:

```sh
(cd rust && cargo build --locked -p oxap-serve --bin oxap-rust-hub)
python3 .claude/skills/verify/scripts/rust-hub-model-metadata.py "$PWD/rust/target/debug/oxap-rust-hub"
```

Require `passed=5/5`, two replies, two listed models, and exit 0. The script
uses an isolated home, a seeded cache, and a loopback model listing. It checks
that describe and list share a capability revision, the named deprecated model
keeps its published facts, and unknown rates, strings, and statuses stay absent.

Require `proxy_cases=4/4` too. The loopback listings let describe distinguish an
ordinary override, a provider proxy assertion, a global override, and a global
proxy assertion. Check the explicit false strict-mode fact for DeepSeek and the
OpenAI token field, store, developer role, and reasoning effort facts.

To check a Rust-only installation with access to the public models.dev catalog,
run the fresh-cache journey:

```sh
python3 .claude/skills/verify/scripts/rust-hub-model-cache-fill.py "$PWD/rust/target/debug/oxap-rust-hub"
```

Require `cache_fill=4/4` and exit 0. The first hub serves the loopback model
listing, fills the cache in the background, and publishes the downloaded
facts. After the cache is aged, a fresh hub must publish the same facts on its
first reply. A rejecting loopback HTTPS proxy must see the second hub's
models.dev connection attempt. Both hubs use the same isolated home and a
fixture login.
