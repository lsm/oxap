# Zig Google Generative AI over loopback

The probe calls the production Zig provider API over HTTP. Use this surface
for Google because the built-in Provider service does not discover Google
models. The fixture sends no traffic beyond loopback and uses a literal
fixture header rather than loading provider credentials.

Follow the shared isolation and verification mutex in SKILL.md. Build from
the repository root and run the probe on the designated test host:

```sh
zig build --build-file zig/build.zig build-google-provider-probe -Doptimize=ReleaseSafe
(
  scratch=$(mktemp -d "${TMPDIR:-/tmp}/oxap-google.XXXXXX")
  trap 'rm -rf "$scratch"' EXIT
  env -i HOME="$scratch" TMPDIR="$scratch" PATH=/usr/bin:/bin NODE_ENV=test zig/zig-out/bin/google-provider-probe
)
```

Require exit 0 and `PASS: 3 Google provider scenarios`.

- Retry sends two byte-identical POST bodies after a 429. A fragmented SSE
  reply produces ten events and a stop with thinking, text, and a tool call
  in order. Check signature carry, tool identity and arguments, and usage
  of 3 input and 6 output tokens, including thinking.
- Cancellation during backoff sends one POST, publishes no stream events,
  and settles with `request cancelled`.
- Cancellation after a thinking delta sends one POST, publishes three
  events, and settles with `request cancelled` once the provider resumes
  sending bytes.

The Zig provider CI group runs the same probe. It uses no live account.
