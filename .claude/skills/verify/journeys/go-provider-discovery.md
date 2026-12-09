# Go provider discovery refresh

With the shared setup in `SKILL.md`, run from the repository root:

```sh
NODE_ENV=test python3 .claude/skills/verify/scripts/go-provider-discovery.py "$EVIDENCE/go-provider-discovery"
```

Require exit 0 and `PASS`. A standalone Go consumer calls the production
discoverer against a loopback models endpoint with an isolated cache and
in-memory credentials. Check that malformed and empty responses preserve a
stale listing or an existing refusal, that pay-as-you-go fallback still reports
a rejected key, and that a healthy refresh restores the coding-plan listing.
The observed models, refused keys and request counts are recorded in `result.txt`.
