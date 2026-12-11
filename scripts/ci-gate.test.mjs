import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import { test } from "node:test";

const workflow = readFileSync(new URL("../.github/workflows/ci.yml", import.meta.url), "utf8");

function script(marker) {
  const [, indent, body] = workflow
    .slice(workflow.indexOf(marker))
    .match(/\n( +)run: \|\n((?:\1 .*\n|\n)+)/);
  return body.replaceAll(new RegExp(`^${indent}  `, "gm"), "");
}

const bash = (code, env) =>
  spawnSync("bash", ["-e", "-c", code], { encoding: "utf8", env: { ...process.env, ...env } });

function gate(results, code = "true") {
  const needs = Object.fromEntries(
    ["test", "go-sdk-smoke", "ts", "changes", "zig"].map((job) => [
      job,
      { result: results[job] ?? "success", outputs: job === "changes" ? { code } : {} },
    ]),
  );
  return bash(script("name: Require every job"), { NEEDS: JSON.stringify(needs) }).status === 0;
}

function changesCode(t, files) {
  const root = mkdtempSync(join(tmpdir(), "ci-gate-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  writeFileSync(join(root, "gh"), `#!/usr/bin/env bash\nprintf '%b' "$LISTED"\n`);
  chmodSync(join(root, "gh"), 0o755);
  const result = bash(script("- id: filter"), {
    PATH: `${root}${delimiter}${process.env.PATH}`,
    LISTED: files.map((file) => `${file}\\n`).join(""),
    FILES: "files",
    GITHUB_OUTPUT: join(root, "output"),
  });
  assert.equal(result.status, 0, result.stderr);
  return readFileSync(join(root, "output"), "utf8").trim();
}

test("every job passing passes", () => {
  assert.equal(gate({}), true);
});

test("a zig run that failed, was cancelled or was skipped on a code change fails", () => {
  for (const result of ["failure", "cancelled", "skipped"]) {
    assert.equal(gate({ zig: result }), false, result);
  }
});

test("a prose-only change may skip zig but nothing else", () => {
  assert.equal(gate({ zig: "skipped" }, "false"), true);
  assert.equal(gate({ zig: "failure" }, "false"), false);
  assert.equal(gate({ zig: "skipped", test: "skipped" }, "false"), false);
});

test("a change listing that failed does not let zig be skipped", () => {
  assert.equal(gate({ changes: "failure", zig: "skipped" }, undefined), false);
  assert.equal(gate({ changes: "failure", zig: "skipped" }, "false"), false);
});

test("only prose skips zig", (t) => {
  assert.equal(changesCode(t, ["docs/a.md", "drafts/b.md", "README.md"]), "code=false");
  assert.equal(changesCode(t, ["zig/README.md"]), "code=true");
  assert.equal(changesCode(t, ["docs/a.md", "zig/a.zig"]), "code=true");
  assert.equal(changesCode(t, []), "code=true");
});

test("All Tests Pass needs every other job of ci.yml", () => {
  const jobs = workflow
    .slice(workflow.indexOf("\njobs:\n"))
    .split("\n")
    .flatMap((line) => line.match(/^  ([A-Za-z0-9_-]+):$/)?.[1] ?? []);
  const needs = workflow.match(/name: All Tests Pass[\s\S]*?needs: \[(.*)\]/)[1].split(", ");
  assert.deepEqual(needs.toSorted(), jobs.filter((job) => job !== "all-tests-pass").toSorted());
});
