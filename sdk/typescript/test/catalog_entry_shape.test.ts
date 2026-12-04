import assert from "node:assert/strict";
import path from "node:path";
import test from "node:test";
import { createOxapClient, OxapProtocolError, type OxapModelsApi } from "../src";

const fixturesDir = path.resolve(__dirname, "../../sdk/typescript/test/fixtures");
const oxapFixtureScript = path.join(fixturesDir, "oxap-server.js");

async function withOxapModels<T>(
  entry: string,
  use: (api: OxapModelsApi) => Promise<T>,
): Promise<T> {
  const client = await createOxapClient({
    command: process.execPath,
    args: [oxapFixtureScript],
    env: { ...process.env, OXAP_FIXTURE_ENTRY: entry },
  });
  try {
    return await use(client.models);
  } finally {
    await client.close();
  }
}

async function refusesNonObjectEntry(
  entry: string,
  use: (api: OxapModelsApi) => Promise<unknown>,
): Promise<void> {
  let caught: unknown;
  try {
    await withOxapModels(entry, use);
  } catch (error) {
    caught = error;
  }
  assert.ok(
    caught instanceof OxapProtocolError,
    `a non-object entry must be refused, got ${String(caught)}`,
  );
  assert.equal(
    (caught as OxapProtocolError).code,
    "malformed_response",
    "a refusal must carry the malformed_response code",
  );
  assert.match(
    (caught as OxapProtocolError).message,
    /model entry must be an object/,
  );
}

test("the OXAP catalog refuses a non-object entry instead of dropping it", async () => {
  await refusesNonObjectEntry("nonobject", (api) => api.list());
});

test("a malformed entry after a valid one is still refused", async () => {
  await refusesNonObjectEntry("trailing-nonobject", (api) => api.list());
});

test("the model_id filter really does skip the valid fixture row", async () => {
  const models = await withOxapModels(
    "default",
    async (api) => (await api.list({ model_id: "no-such-model" })).models,
  );
  assert.equal(
    models.length,
    0,
    "a local model_id filter matching nothing must yield no models",
  );
});

test("a malformed entry is refused even when a local filter skipped the valid row", async () => {
  await refusesNonObjectEntry("trailing-nonobject", (api) =>
    api.list({ model_id: "no-such-model" }),
  );
});

test("the unfiltered catalog still lists the fixture model", async () => {
  const models = await withOxapModels("default", async (api) => (await api.list()).models);
  assert.equal(models.length, 1);
  assert.equal(models[0].model_id, "mock");
});
