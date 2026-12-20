# Long quota lockout

Use the loopback server, isolated home, sandbox and PTY setup from
`scripts/tui-usage-meter.py` in this skill. Set the fixture API to
`openai-completions` in both configuration files and keep `auth: none`.
Answer every POST immediately with HTTP 429, `Retry-After: 518400`,
JSON content type, an accurate content length and this body.

```json
{"error":{"message":"Weekly quota exhausted","type":"rate_limit_error"}}
```

Run `oxap run hello` and submit `hello` in the TUI separately. Allow five
seconds per turn. Count the separate TUI title request independently.
Require one POST per user turn and a visible HTTP 429 with the
quota message. Require a nonzero CLI exit. Check that the TUI stays idle
for four seconds, accepts `/quit` and exits zero. Before the fix both turns
make repeated requests
and time out without displaying the error.
