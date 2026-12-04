import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { promises as fs } from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { resolveOxapBinary } from "../src";

const ENV_BINARY_PATH = "OXAP_SDK_BINARY_PATH";
const ENV_BINARY_URL = "OXAP_SDK_BINARY_URL";
const ENV_BINARY_SHA256 = "OXAP_SDK_BINARY_SHA256";

const RESOLVER_ENV = [
  ENV_BINARY_PATH,
  ENV_BINARY_URL,
  ENV_BINARY_SHA256,
  "PATH",
];

function clearResolverEnv(): () => void {
  const previous = new Map(RESOLVER_ENV.map((name) => [name, process.env[name]]));
  for (const name of RESOLVER_ENV) delete process.env[name];
  return () => {
    for (const [name, value] of previous) {
      if (value === undefined) delete process.env[name];
      else process.env[name] = value;
    }
  };
}

function binaryName(name: string): string {
  return process.platform === "win32" ? `${name}.exe` : name;
}

async function writeStub(dir: string, name: string): Promise<string> {
  const stub = path.join(dir, binaryName(name));
  await fs.mkdir(dir, { recursive: true });
  await fs.writeFile(stub, "#!/bin/sh\n", { mode: 0o755 });
  return stub;
}

async function tempDir(t: { after(fn: () => unknown): void }, prefix: string): Promise<string> {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), prefix));
  t.after(() => fs.rm(dir, { recursive: true, force: true }));
  return dir;
}

function rejectAllModules(specifier: string): string {
  throw new Error(`Cannot find module '${specifier}'`);
}

const emptyPath = async (t: { after(fn: () => unknown): void }): Promise<string> => tempDir(t, "oxap-empty-path-");

test("resolveOxapBinary prefers OXAP_SDK_BINARY_PATH override", async (t) => {
  t.after(clearResolverEnv());
  const temp = await tempDir(t, "oxap-bin-path-");
  const binaryPath = path.join(temp, "oxap");
  await fs.writeFile(binaryPath, "fixture");

  process.env[ENV_BINARY_PATH] = binaryPath;
  assert.equal(await resolveOxapBinary(), binaryPath);
});

test("resolveOxapBinary rejects URL override without checksum", async (t) => {
  t.after(clearResolverEnv());
  const cacheDir = await tempDir(t, "oxap-cache-");
  process.env[ENV_BINARY_URL] = "http://127.0.0.1:1/oxap-test.bin";
  await assert.rejects(
    () => resolveOxapBinary({ cacheDir }),
    /SHA256 checksum is required when downloading oxap binary from URL/,
  );
});

test("resolveOxapBinary rejects resolver URL option without checksum", async (t) => {
  t.after(clearResolverEnv());
  await assert.rejects(
    () =>
      // @ts-expect-error URL resolver options must include checksumSha256.
      resolveOxapBinary({
        binaryUrl: "http://127.0.0.1:1/oxap-test.bin",
      }),
    /SHA256 checksum is required when downloading oxap binary from URL/,
  );
});

test("resolveOxapBinary downloads URL override to cache with checksum", async (t) => {
  t.after(clearResolverEnv());
  const payload = Buffer.from("oxap-binary-content");
  const checksum = createHash("sha256").update(payload).digest("hex");
  const cacheDir = await tempDir(t, "oxap-cache-");

  const server = http.createServer((_req, res) => {
    res.writeHead(200, { "Content-Type": "application/octet-stream" });
    res.end(payload);
  });
  await new Promise<void>((resolve) => server.listen(0, resolve));
  const address = server.address();
  if (!address || typeof address === "string") {
    server.close();
    throw new Error("test server did not expose a TCP address");
  }

  process.env[ENV_BINARY_URL] = `http://127.0.0.1:${address.port}/oxap-test.bin`;
  process.env[ENV_BINARY_SHA256] = checksum;
  try {
    const resolved = await resolveOxapBinary({ cacheDir });
    const downloaded = await fs.readFile(resolved);
    assert.equal(downloaded.toString("utf8"), payload.toString("utf8"));
  } finally {
    await new Promise<void>((resolve) => server.close(() => resolve()));
  }
});

test("resolveOxapBinary leaves no temp file when the download cannot be finalized", async (t) => {
  t.after(clearResolverEnv());
  const payload = Buffer.from("oxap-binary-content-for-rename-failure");
  const checksum = createHash("sha256").update(payload).digest("hex");
  const cacheDir = await tempDir(t, "oxap-cache-fail-");
  const cachePath = path.join(cacheDir, "oxap-test.bin");

  const server = http.createServer((_req, res) => {
    res.writeHead(200, { "Content-Type": "application/octet-stream" });
    void (async () => {
      await fs.mkdir(cachePath, { recursive: true });
      await fs.writeFile(path.join(cachePath, "occupant"), "x");
      res.end(payload);
    })();
  });
  await new Promise<void>((resolve) => server.listen(0, resolve));
  const address = server.address();
  if (!address || typeof address === "string") {
    server.close();
    throw new Error("test server did not expose a TCP address");
  }

  process.env[ENV_BINARY_URL] = `http://127.0.0.1:${address.port}/oxap-test.bin`;
  process.env[ENV_BINARY_SHA256] = checksum;
  try {
    await assert.rejects(resolveOxapBinary({ cacheDir }));
    await assert.rejects(fs.stat(`${cachePath}.tmp`), (error: NodeJS.ErrnoException) => error.code === "ENOENT");
  } finally {
    await new Promise<void>((resolve) => server.close(() => resolve()));
  }
});

test("resolveOxapBinary finds the oxap local build", async (t) => {
  t.after(clearResolverEnv());
  const cwd = await tempDir(t, "oxap-local-");
  const local = await writeStub(path.join(cwd, "zig", "zig-out", "bin"), "oxap");

  assert.equal(await resolveOxapBinary({ cwd, resolveModule: rejectAllModules }), local);
});

test("resolveOxapBinary finds oxap on PATH", async (t) => {
  t.after(clearResolverEnv());
  const pathDir = await tempDir(t, "oxap-path-");
  const preferred = await writeStub(pathDir, "oxap");

  process.env.PATH = pathDir;
  assert.equal(await resolveOxapBinary({ cwd: await tempDir(t, "oxap-empty-cwd-"), resolveModule: rejectAllModules }), preferred);
});

test("resolveOxapBinary reports the oxap name when nothing is found", async (t) => {
  t.after(clearResolverEnv());
  process.env.PATH = await emptyPath(t);
  assert.equal(
    await resolveOxapBinary({ cwd: await tempDir(t, "oxap-empty-cwd-"), resolveModule: rejectAllModules }),
    binaryName("oxap"),
  );
});

test("resolveOxapBinary prefers the oxap bundled binary", async (t) => {
  t.after(clearResolverEnv());
  const specifiers: string[] = [];
  const bundled = `@oxap/cli-${process.platform}-${process.arch}`;
  const resolveModule = (specifier: string): string => {
    specifiers.push(specifier);
    return path.join(path.sep, "bundled", "bin", path.basename(specifier));
  };

  assert.equal(
    await resolveOxapBinary({ resolveModule }),
    path.join(path.sep, "bundled", "bin", binaryName("oxap")),
  );
  assert.deepEqual(specifiers, [`${bundled}/bin/${binaryName("oxap")}`]);
});

test("resolveOxapBinary resolves the binary from the @oxap/cli platform package", async (t) => {
  t.after(clearResolverEnv());
  process.env.PATH = await emptyPath(t);
  const oxapPackage = `@oxap/cli-${process.platform}-${process.arch}`;
  const resolveModule = (specifier: string): string => {
    if (!specifier.startsWith(`${oxapPackage}/`)) throw new Error(`Cannot find module '${specifier}'`);
    return path.join(path.sep, "oxap-cli", "bin", path.basename(specifier));
  };

  assert.equal(
    await resolveOxapBinary({ cwd: await tempDir(t, "oxap-empty-cwd-"), resolveModule }),
    path.join(path.sep, "oxap-cli", "bin", binaryName("oxap")),
  );
});

function urlServer(payloads: Map<string, Buffer>): Promise<{ url: string; requests: string[]; close: () => Promise<void> }> {
  const requests: string[] = [];
  const server = http.createServer((req, res) => {
    const body = payloads.get(req.url ?? "");
    if (!body) {
      res.writeHead(404);
      res.end();
      return;
    }
    requests.push(req.url ?? "");
    res.writeHead(200, { "Content-Type": "application/octet-stream" });
    res.end(body);
  });
  return new Promise((resolve) => {
    server.listen(0, () => {
      const address = server.address();
      if (!address || typeof address === "string") {
        server.close();
        throw new Error("test server did not expose a TCP address");
      }
      resolve({
        url: `http://127.0.0.1:${address.port}`,
        requests,
        close: () => new Promise<void>((done) => server.close(() => done())),
      });
    });
  });
}

test("resolveOxapBinary takes the option checksum for an environment URL", async (t) => {
  t.after(clearResolverEnv());
  const payload = Buffer.from("env-url-option-checksum");
  const checksum = createHash("sha256").update(payload).digest("hex");
  const server = await urlServer(new Map([["/dist/oxap", payload]]));
  try {
    process.env[ENV_BINARY_URL] = `${server.url}/dist/oxap`;
    const resolved = await resolveOxapBinary({
      checksumSha256: checksum,
      cacheDir: await tempDir(t, "oxap-env-option-checksum-"),
    });
    assert.deepEqual((await fs.readFile(resolved)).toString("utf8"), payload.toString("utf8"));
  } finally {
    await server.close();
  }
});

test("resolveOxapBinary takes OXAP_SDK_BINARY_SHA256 over the option checksum for an option URL", async (t) => {
  t.after(clearResolverEnv());
  const payload = Buffer.from("option-url");
  const checksum = createHash("sha256").update(payload).digest("hex");
  const wrong = "0".repeat(64);
  const server = await urlServer(new Map([["/dist/custom", payload]]));
  try {
    process.env[ENV_BINARY_SHA256] = checksum;
    const preferred = await resolveOxapBinary({
      binaryUrl: `${server.url}/dist/custom`,
      checksumSha256: wrong,
      cacheDir: await tempDir(t, "oxap-url-option-oxap-"),
    });
    assert.deepEqual((await fs.readFile(preferred)).toString("utf8"), payload.toString("utf8"));
  } finally {
    await server.close();
  }
});
