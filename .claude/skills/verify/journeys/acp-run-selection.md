# Pinned ACP run selection

Follow shared isolation and mutex setup in `SKILL.md`. Set
`ACP_SCHEMA_SOURCE` to the extracted ACP source archive and `CAGENT_BIN`
to the executable cagent release asset from the pins in
`harnesses/acp.json`. The replay accepts the macOS arm64 and Linux x64
cagent assets. On macOS the binary must be outside the real home, which
the sandbox blocks.

```sh
python3 research/acp-run-selection-probe.py "$ACP_SCHEMA_SOURCE" "$CAGENT_BIN"
```

Require exit 0, the pinned schema match, and four method-not-found
replies. Both prompts must finish at a credential-free loopback provider.
It must see the same four tool names and the configured fixture skill in
both requests, despite the second prompt's selections. Require cagent
exit 0 on stdin EOF.
