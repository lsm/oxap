# Azure Responses over Rust provider stdio

Run from the repository root with the Verify lock held:

```sh
python3 .claude/skills/verify/scripts/rust-azure-wire.py --output-dir "$EVIDENCE/azure-wire"
```

Require `passed=5/5`, `endpoint_exit=0` and exactly one upstream post. The
stdio consumer starts the real Rust endpoint with an Azure deployment supplied
to the runner. It describes and lists the deployment on `openai-responses`,
then accepts an inference using that model reference. The loopback peer checks
the Azure request path, API-key authentication, output cap and strict tool
schema. It sends Responses SSE and the endpoint settles with the streamed
text. `results.json` retains the frames and peer observations. Discovery and
live Azure access are outside this journey.
