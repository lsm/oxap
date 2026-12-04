import assert from "node:assert/strict";
import test from "node:test";
import { join } from "node:path";
import { createOxapClient, OxapUnsupportedFeatureError } from "../src/oxap_client";
import { OxapAuthRequiredError } from "../src/execution_types";

const fixture = join(process.cwd(), "sdk/typescript/test/fixtures/oxap-server.js");

test("combined OXAP stdio exposes provider models, inference, and agent runs", async () => {
  const client = await createOxapClient({ command: process.execPath, args: [fixture] });
  try {
    const models = await client.models.list();
    assert.equal(models.models[0]?.model_ref, "fixture/openai-responses@mock");

    const request = { model_ref: "fixture/openai-responses@mock", messages: [{ role: "user" as const, content: "hello" }] };
    const inference = await client.provider.complete(request);
    assert.equal(inference.message.content, "provider works");
    assert.deepEqual(inference.usage, { input: 1, output: 2, cache_read: 40, cache_write: 0, reasoning: 1, total: 43 });

    const run = await client.agent.run(request);
    assert.equal(run.message.content, "agent works");
    assert.deepEqual(run.usage, { input: 2, output: 3 });
    await client.agent.run({ ...request, options: { session_id: "existing-session" } });
    await client.agent.run({ ...request, options: { session_id: "existing-session" } });
    await client.agent.switchModel("existing-session", "fixture/openai-responses@switched");
    const selected = await client.agent.runSelected("existing-session", request.messages);
    assert.equal(selected.message.content, "agent works");
    assert.equal(selected.model_id, "switched");
    const streamed = [];
    for await (const event of client.agent.streamSelected("existing-session", request.messages)) streamed.push(event);
    assert.deepEqual(streamed.filter((event) => event.type === "text_delta").map((event) => event.delta), ["agent works"]);
  } finally {
    await client.close();
  }
});

test("agent tools and settings travel over OXAP, and temperature and provider callbacks are refused", async () => {
  const client = await createOxapClient({ command: process.execPath, args: [fixture] });
  try {
    const invoked: unknown[] = [];
    const lookup = { name: "lookup", description: "look a word up", parameters_schema_json: "{}", execute: (args: Record<string, unknown>, context: { tool_call_id: string }) => {
      invoked.push([args, context.tool_call_id]);
      return "a native tool";
    } };
    const ran = await client.agent.run({ model_ref: "fixture/openai-responses@tool", messages: [{ role: "user", content: "hello" }], tools: [lookup] });
    assert.equal(ran.message.content, "lookup owned by sdk from oxap said a native tool (error undefined) as sdk");
    assert.deepEqual(invoked, [[{ word: "oxap" }, "call-1"]]);
    const kinds: string[] = [];
    for await (const event of client.agent.stream({ model_ref: "fixture/openai-responses@tool", messages: [{ role: "user", content: "hello" }], tools: [lookup] })) kinds.push(event.type);
    assert.deepEqual(kinds, ["agent_start", "tool_execution_start", "tool_execution_end", "agent_end"]);
    const reused = { model_ref: "fixture/openai-responses@tool", messages: [{ role: "user" as const, content: "hello" }] };
    await client.agent.run({ ...reused, tools: [lookup], options: { session_id: "tooled" } });
    await client.agent.run({ ...reused, options: { session_id: "tooled" } });
    const spare = { name: "spare", description: "unused", parameters_schema_json: '{"type":"object","properties":{}}' };
    await client.agent.run({ ...reused, tools: [lookup, spare], options: { session_id: "paired" } });
    await client.agent.run({ ...reused, tools: [{ ...spare, parameters_schema_json: '{ "properties": {}, "type": "object" }' }, lookup], options: { session_id: "paired" } });
    const later: unknown[] = [];
    const replacement = { ...lookup, execute: (args: Record<string, unknown>) => { later.push(args); return "replaced"; } };
    await client.agent.run({ ...reused, tools: [replacement], options: { session_id: "tooled" } });
    await client.agent.run({ ...reused, options: { session_id: "tooled" } });
    assert.equal(later.length, 2, "a run without tools uses the callbacks the latest run on the session supplied");
    assert.equal(invoked.length, 6, "a later run on a session uses the tools it was opened with");
    await assert.rejects(() => client.agent.run({ ...reused, options: { session_id: "tooled", reasoning_effort: "high" } }),
      (error: unknown) => error instanceof OxapUnsupportedFeatureError);
    const tuned = { model_ref: "fixture/openai-responses@settings", messages: [{ role: "user" as const, content: "hello" }] };
    await client.agent.run({ ...tuned, options: { session_id: "tuned", reasoning_effort: "high", max_tokens: 32 } });
    assert.equal((await client.agent.run({ ...tuned, options: { session_id: "tuned", max_tokens: 32 } })).message.content, "reasoning=high output=32 user_input=false participant=sdk");
    await client.agent.run({ ...tuned, tools: [], options: { session_id: "tuned", reasoning_effort: "high" } });
    await assert.rejects(() => client.agent.run({ ...tuned, options: { session_id: "tuned", max_tokens: 64 } }),
      (error: unknown) => error instanceof OxapUnsupportedFeatureError);
    const settings = await client.agent.run({ model_ref: "fixture/openai-responses@settings", messages: [{ role: "user", content: "hello" }], options: { max_tokens: 32, reasoning_effort: "ultra" } });
    assert.equal(settings.message.content, "reasoning=ultra output=32 user_input=false participant=sdk");
    await assert.rejects(() => client.agent.run({ model_ref: "fixture/openai-responses@settings", messages: [{ role: "user", content: "hello" }], options: { max_tokens: 0 } }),
      (error: unknown) => error instanceof Error && (error as { code?: string }).code === "invalid_request");
    await assert.rejects(() => client.agent.run({ model_ref: "fixture/openai-responses@settings", messages: [{ role: "user", content: "hello" }], options: { reasoning_effort: "minimal" } }),
      (error: unknown) => error instanceof OxapUnsupportedFeatureError);
    await assert.rejects(() => client.agent.run({ model_ref: "fixture/openai-responses@settings", messages: [{ role: "user", content: "hello" }], options: { headers: { "x-opencode-session": "video-7" } } }),
      (error: unknown) => error instanceof OxapUnsupportedFeatureError);
    const aborting = new AbortController();
    const hanging = { name: "lookup", description: "never answers", parameters_schema_json: "{}", execute: () => { aborting.abort(); return new Promise<string>(() => {}); } };
    await assert.rejects(() => client.agent.run({ model_ref: "fixture/openai-responses@tool", messages: [{ role: "user", content: "hello" }], tools: [hanging], options: { signal: aborting.signal } }),
      (error: unknown) => error instanceof Error && error.name === "AbortError");
    await assert.rejects(() => client.agent.run({
      model_ref: "fixture/openai-responses@mock",
      messages: [{ role: "user", content: "hello" }],
      options: { temperature: 0.5 },
    }), (error: unknown) => error instanceof OxapUnsupportedFeatureError && error.code === "unsupported_feature");
    await assert.rejects(() => client.provider.complete({
      model_ref: "fixture/openai-responses@mock",
      messages: [{ role: "user", content: "hello" }],
      tools: [{ name: "local", description: "local", parameters_schema_json: "{}", execute: () => "ok" }],
    }), (error: unknown) => error instanceof OxapUnsupportedFeatureError);
  } finally {
    await client.close();
  }
});

test("an agent-only endpoint connects, runs agents, and refuses the provider and models APIs", async () => {
  const client = await createOxapClient({ command: process.execPath, args: [fixture], env: { ...process.env, OXAP_FIXTURE_AGENT_ONLY: "1" } });
  try {
    const messages = [{ role: "user" as const, content: "hello" }];
    assert.equal((await client.agent.run({ model_ref: "fixture/openai-responses@mock", messages })).message.content, "agent works");
    await assert.rejects(() => client.models.list(), (error: unknown) => error instanceof OxapUnsupportedFeatureError);
    await assert.rejects(() => client.provider.complete({ model_ref: "fixture/openai-responses@mock", messages }), (error: unknown) => error instanceof OxapUnsupportedFeatureError);
  } finally {
    await client.close();
  }
});

test("a provider describe that fails for any reason but a refusal fails the connection", async () => {
  await assert.rejects(() => createOxapClient({ command: process.execPath, args: [fixture], env: { ...process.env, OXAP_FIXTURE_DESCRIBE_FAILS: "1" } }).then(async (client) => { await client.close(); return client; }),
    (error: unknown) => error instanceof Error && error.message === "provider registry unavailable");
});

test("a malformed provider describe fails the connection rather than reading as agent-only", async () => {
  for (const line of ["{\"broken\":", "[1,2,3]", "42", "true", "null"]) {
    await assert.rejects(() => createOxapClient({ command: process.execPath, args: [fixture], env: { ...process.env, OXAP_FIXTURE_DESCRIBE_GARBAGE: line } }).then(async (client) => { await client.close(); return client; }),
      (error: unknown) => error instanceof Error && (error as { code?: string }).code === "malformed_response" && error.message === "invalid OXAP frame", line);
  }
});

test("a reply on the retired wire fails the connection and names both wires", async () => {
  const client = await createOxapClient({ command: process.execPath, args: [fixture], env: { ...process.env, OXAP_FIXTURE_RETIRED: "1" } });
  try {
    await assert.rejects(() => client.models.list(),
      (error: unknown) => error instanceof Error && (error as { code?: string }).code === "version_mismatch"
        && error.message.includes("open-agent-protocol 0.1, not oxap 0.2"));
  } finally {
    await client.close();
  }
});

test("a quiet stream outlives the reply timeout, and only an idle timeout the caller set ends it", async () => {
  const messages = [{ role: "user" as const, content: "hello" }];
  const patient = await createOxapClient({ command: process.execPath, args: [fixture], responseTimeoutMs: 150 });
  try {
    assert.equal((await patient.agent.run({ model_ref: "fixture/openai-responses@slow", messages })).message.content, "slow agent");
    assert.equal((await patient.provider.complete({ model_ref: "fixture/openai-responses@slow", messages })).message.content, "slow provider");
  } finally {
    await patient.close();
  }
  const failing = await createOxapClient({ command: process.execPath, args: [fixture] });
  try {
    await assert.rejects(() => failing.provider.complete({ model_ref: "fixture/openai-responses@accepted-then-malformed", messages, options: { signal: AbortSignal.timeout(2000) } }), /invalid OXAP frame/);
  } finally {
    await failing.close();
  }
  const impatient = await createOxapClient({ command: process.execPath, args: [fixture], idleTimeoutMs: 150 });
  try {
    await assert.rejects(() => impatient.agent.run({ model_ref: "fixture/openai-responses@slow", messages }), /timed out waiting for OXAP event after 150ms/);
    await assert.rejects(() => impatient.provider.complete({ model_ref: "fixture/openai-responses@slow", messages }), /timed out waiting for OXAP event after 150ms/);
  } finally {
    await impatient.close();
  }
});

test("an endpoint that would ignore tools or an output limit has them refused client-side", async () => {
  const client = await createOxapClient({ command: process.execPath, args: [fixture], env: { ...process.env, OXAP_FIXTURE_BARE: "1" } });
  try {
    const messages = [{ role: "user" as const, content: "hello" }];
    await assert.rejects(() => client.agent.run({ model_ref: "fixture/openai-responses@tool", messages, tools: [{ name: "lookup", description: "", parameters_schema_json: "{}", execute: () => "ok" }] }),
      (error: unknown) => error instanceof OxapUnsupportedFeatureError);
    await assert.rejects(() => client.agent.run({ model_ref: "fixture/openai-responses@settings", messages, options: { max_tokens: 10 } }),
      (error: unknown) => error instanceof OxapUnsupportedFeatureError);
    const plain = await client.agent.run({ model_ref: "fixture/openai-responses@settings", messages });
    assert.match(String(plain.message.content), /output=undefined user_input=undefined/);
  } finally {
    await client.close();
  }
});

test("an auth failure after a client tool ran is not retried, so the tool runs once", async () => {
  const client = await createOxapClient({ command: process.execPath, args: [fixture], auth: { auth_retry_policy: "auto_once" } });
  try {
    let calls = 0;
    await assert.rejects(() => client.agent.run({ model_ref: "fixture/openai-responses@tool-then-login", messages: [{ role: "user", content: "hello" }],
      tools: [{ name: "lookup", description: "", parameters_schema_json: "{}", execute: () => { calls += 1; return "ok"; } }] }),
      (error: unknown) => error instanceof OxapAuthRequiredError);
    assert.equal(calls, 1);
  } finally {
    await client.close();
  }
});

test("OXAP auth discovery, URL, progress, and terminal completion", async () => {
  const client = await createOxapClient({ command: process.execPath, args: [fixture] });
  try {
    assert.equal((await client.auth.listProviders())[0]?.auth_status, "login_required");
    const seen: string[] = [];
    await client.auth.login("fixture", {
      onEvent: (event) => seen.push(event.type),
    });
    assert.deepEqual(seen, ["auth_url", "progress", "success"]);
    assert.equal((await client.auth.listProviders())[0]?.auth_status, "authenticated");
  } finally {
    await client.close();
  }
});

test("OXAP provider and agent auto-once login retry only after auth rejection", async () => {
  for (const channel of ["provider", "agent"] as const) {
    const client = await createOxapClient({ command: process.execPath, args: [fixture], auth: {
      auth_retry_policy: "auto_once",
    } });
    try {
      const request = { model_ref: "fixture/openai-responses@needs-login", messages: [{ role: "user" as const, content: "hello" }] };
      const result = channel === "provider" ? await client.provider.complete(request) : await client.agent.run(request);
      assert.equal(result.message.content, channel === "provider" ? "provider works" : "agent works");
      assert.equal((await client.auth.listProviders())[0]?.auth_status, "authenticated");
    } finally {
      await client.close();
    }
  }
});

test("OXAP browser login needs no prompt handler", async () => {
  const client = await createOxapClient({ command: process.execPath, args: [fixture] });
  try {
    await client.auth.login("fixture");
  } finally {
    await client.close();
  }
});

test("OXAP manual prompt fails closed", async () => {
  const client = await createOxapClient({ command: process.execPath, args: [fixture] });
  try {
    await assert.rejects(() => client.auth.login("manual"),
      (error: unknown) => error instanceof Error && "code" in error && error.code === "auth_input_unavailable");
  } finally {
    await client.close();
  }
});

test("direct OXAP completion preserves structured assistant parts and hides partial tool arguments", async () => {
  const client = await createOxapClient({ command: process.execPath, args: [fixture] });
  const request = { model_ref: "fixture/openai-responses@structured", messages: [{ role: "user" as const, content: "hello" }] };
  try {
    const completed = await client.provider.complete(request);
    assert.deepEqual(completed.message.content, [
      { type: "thinking", thinking: "thinking", thinking_signature: "reasoning-carry" },
      { type: "tool_call", tool_call_id: "call-1", name: "lookup", arguments_json: '{"city":"Paris"}', carry: "tool-carry" },
      { type: "tool_result", tool_call_id: "call-0", tool_name: "", content: "prior result", is_error: false },
      { type: "image", data: "aGVsbG8=", mime_type: "image/png" },
      { type: "text", text: "answer" },
    ]);
    const events = [];
    for await (const event of client.provider.stream(request)) events.push(event);
    assert.deepEqual(events.filter((event) => event.type === "text_delta").map((event) => event.delta), ["provider works"]);
    assert.deepEqual(events.filter((event) => event.type === "tool_call").map((event) => event.arguments_json), ['{"city":"Paris"}']);
  } finally { await client.close(); }
});

test("reasoning off asks the endpoint to disable reasoning rather than sending nothing", async () => {
  const client = await createOxapClient({ command: process.execPath, args: [fixture] });
  try {
    for (const [effort, enabled] of [["off", false], ["low", true]] as const) {
      const completed = await client.provider.complete({
        model_ref: "fixture/openai-responses@echo",
        messages: [{ role: "user", content: "hello" }],
        options: { reasoning_effort: effort },
      });
      const sent = JSON.parse(completed.message.content as string);
      assert.deepEqual(sent.reasoning, { enabled, effort });
    }
  } finally { await client.close(); }
});

test("direct OXAP request uses JSON input_schema and metadata, and correlates tool result follow-up", async () => {
  const client = await createOxapClient({ command: process.execPath, args: [fixture] });
  try {
    const completed = await client.provider.complete({
      model_ref: "fixture/openai-responses@echo",
      messages: [
        { role: "assistant", content: [{ type: "tool_call", tool_call_id: "call-1", name: "lookup", arguments_json: '{"city":"Paris"}', carry: "tool-carry" }] },
        { role: "tool", tool_call_id: "call-1", content: "sunny" },
      ],
      tools: [{ name: "lookup", description: "City lookup", parameters_schema_json: '{"type":"object","properties":{"city":{"type":"string"}},"required":["city"]}' }],
      options: { metadata: { trace: "test" }, headers: { "x-opencode-session": "video-7" } },
    });
    assert.equal(typeof completed.message.content, "string");
    const sent = JSON.parse(completed.message.content as string);
    assert.deepEqual(sent.tools, [{ name: "lookup", description: "City lookup", input_schema: { type: "object", properties: { city: { type: "string" } }, required: ["city"] } }]);
    assert.deepEqual(sent.metadata, { trace: "test" });
    assert.deepEqual(sent.headers, { "x-opencode-session": "video-7" });
    assert.equal(sent.metadata_json, undefined);
    assert.deepEqual(sent.messages[0].content, [{ type: "tool_call", tool_call_id: "call-1", name: "lookup", arguments_json: { city: "Paris" }, carry: "tool-carry" }]);
    assert.deepEqual(sent.messages[1], { role: "tool", content: [{ type: "tool_result", tool_call_id: "call-1", result: "sunny" }] });
  } finally { await client.close(); }
});

test("OXAP credential_rejected is a typed auth-required error", async () => {
  const client = await createOxapClient({ command: process.execPath, args: [fixture] });
  try {
    await assert.rejects(() => client.provider.complete({
      model_ref: "fixture/openai-responses@credential-rejected", messages: [{ role: "user", content: "hello" }],
    }), (error: unknown) => error instanceof OxapAuthRequiredError && error.provider_id === "fixture");
  } finally { await client.close(); }
});

test("malformed OXAP frames do not disclose their contents in diagnostics", async () => {
  const client = await createOxapClient({ command: process.execPath, args: [fixture] });
  try {
    await assert.rejects(() => client.provider.complete({
      model_ref: "fixture/openai-responses@malformed-frame", messages: [{ role: "user", content: "hello" }],
    }), (error: unknown) => error instanceof Error && error.message === "invalid OXAP frame" && !error.message.includes("secret-code"));
  } finally { await client.close(); }
});

test("real combined oxap exposes both profiles and auth status without login or inference", {
  skip: !process.env.OXAP_SDK_OXAP_BINARY_PATH,
}, async () => {
  const client = await createOxapClient({ command: process.env.OXAP_SDK_OXAP_BINARY_PATH });
  try {
    assert.ok((await client.auth.listProviders()).length > 0);
    assert.ok((await client.models.list({ include_login_required: true })).models.length > 0);
  } finally {
    await client.close();
  }
});
