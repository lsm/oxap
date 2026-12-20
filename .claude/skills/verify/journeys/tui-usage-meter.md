# Read the quota in the TUI status line

Run under the verify lock with a fresh evidence directory, on macOS or Linux.

```sh
zig build --build-file zig/build.zig --cache-dir "$EVIDENCE/cache" --prefix "$EVIDENCE" -Doptimize=ReleaseSafe
python3 .claude/skills/verify/scripts/tui-usage-meter.py "$EVIDENCE/bin/oxap" --output-dir "$EVIDENCE/tui-usage-meter"
```

A loopback provider answers one prompt with two rate limits. The requests
limit is 92% used and resets after 8 seconds. The input token limit is 63%
used and resets after 16 seconds. The status line must show no meter before
the prompt, then `requests 92% used`, then `input_tokens 63% used`, then no
meter. The prompt and the session title each send one request, and no request
follows the second meter. Expect exit 0 from `/quit`. Inspect `requests.txt`,
`input.txt` and `expired.txt` for the rendered rows.

The age of a stale reading needs a failing vendor endpoint, which the catalog
fixes to the vendor's host. The unit test in `zig/src/tui/app.zig` covers it.
Another unit test there checks that a spent Z.AI tool quota gives way to the
inference window, and that nothing shows when only the tool quota is left.
