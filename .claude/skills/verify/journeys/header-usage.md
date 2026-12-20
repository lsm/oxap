# Read rate limits after inference

Use the verify lock and a fresh evidence directory. Run from the repository root.

```sh
zig build --build-file zig/build.zig --cache-dir "$EVIDENCE/cache" --prefix "$EVIDENCE" -Doptimize=ReleaseSafe install verify-provider-usage
python3 .claude/skills/verify/scripts/header-usage.py "$EVIDENCE/bin/oxap"
```

The replay feeds the response heads in `scripts/header-usage.zig` to the
snapshot once and prints through the CLI formatter. With no more traffic,
the OpenAI requests meter disappears at 1,500 ms and the Anthropic requests
meter at 5,000 ms. The two token meters without resets disappear at 60,000 ms.
The OpenAI token meter remains until 62,000 ms. Check the eight printed
counts, the empty reading for a second credential and the final three
endpoint windows alongside two rate meters with no fifth fetch.
After 64 distinct credentials expire without a read, recording another
response must leave just one active credential in the cache.

The loopback provider returns HTTP 400 to each inference request.
The same `oxap serve` process must report 42 input tokens remaining on
Anthropic Messages and exhausted requests on OpenAI Chat Completions and
Responses. Chat Completions allows anonymous access but uses a synthetic
stored credential. Check that the inference carries authorization and the
usage read returns its meter. Unknown fields must be absent.

Grant two synthetic credentials over the socket for the first provider.
After inference with each, read both grants by reference and the original
anonymous identity. Expect 45, 46 and 42 remaining respectively. A reference
for another provider and an unknown reference must each yield
`credential_missing`. The DeepSeek override must withhold its synthetic stored
credential and return the anonymous requests meter with zero remaining.
Expect seven successful usage replies, two refusals,
six HTTP requests total and exit 0. The isolated home needs no live account.
