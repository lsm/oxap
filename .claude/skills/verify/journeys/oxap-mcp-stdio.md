# Served oxap stdio MCP tools

Build ReleaseSafe with the shared setup in `SKILL.md`, then run from the repository root:

```sh
NODE_ENV=test python3 .claude/skills/verify/scripts/oxap-mcp-stdio.py /tmp/oxap-mcp-stdio-<unique-name>
```

Require exit 0 and `PASS`. The isolated hub uses a synthetic loopback provider and a fake stdio MCP server. Inspect `mcp.jsonl` and `provider-requests.json` for discovery, attached-source metadata, a provided tool attributed to that source, allowlisted environment forwarding and precedence, a tool call, and its returned text. The journey also checks an unsupported source refusal and rejects an unallowlisted environment name, validates a bad model before starting the server, preserves attachment refusal precedence on duplicate opens, and observes the server exit on stdin EOF. No live credentials or external providers are used.

The adapter CI group also checks that source descriptions survive reuse of the open-request buffer.
