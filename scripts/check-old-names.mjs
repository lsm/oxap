#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

const ROOT = execFileSync("git", ["rev-parse", "--show-toplevel"], { encoding: "utf8" }).trim();
const BASELINE = "scripts/old-names-baseline.json";
const EXEMPT = new Set([BASELINE, "CHANGELOG.md", "docs/install.md"]);
const EXEMPT_PREFIXES = ["decisions/", "fixtures/adapters/", "research/"];
const INSENSITIVE = /oapx|makai|open[\s_-]?agent[\s_-]?protocol|goap|(?<![A-Za-z])oap/gi;
const CAMEL = /(?<=[a-z0-9])(?:Oap|OAP)/g;

export function countOldNames(text) {
  return (text.match(INSENSITIVE) ?? []).length + (text.match(CAMEL) ?? []).length;
}

function trackedFiles() {
  return execFileSync("git", ["ls-files", "-z"], { cwd: ROOT, encoding: "utf8", maxBuffer: 1 << 28 })
    .split("\0")
    .filter((path) => path.length > 0 && !EXEMPT.has(path) && !EXEMPT_PREFIXES.some((prefix) => path.startsWith(prefix)));
}

function scan() {
  const counts = {};
  for (const path of trackedFiles()) {
    let count = countOldNames(path);
    let bytes;
    try {
      bytes = readFileSync(resolve(ROOT, path));
    } catch {
      bytes = Buffer.alloc(0);
    }
    if (!bytes.subarray(0, 8000).includes(0)) count += countOldNames(bytes.toString("utf8"));
    if (count > 0) counts[path] = count;
  }
  return counts;
}

function readBaseline() {
  if (!existsSync(resolve(ROOT, BASELINE))) return null;
  return JSON.parse(readFileSync(resolve(ROOT, BASELINE), "utf8"));
}

function baseBaseline(revision) {
  execFileSync("git", ["cat-file", "-e", `${revision}^{commit}`], { cwd: ROOT, stdio: "ignore" });
  try {
    return JSON.parse(execFileSync("git", ["show", `${revision}:${BASELINE}`], { cwd: ROOT, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }));
  } catch {
    return null;
  }
}

function renamedFrom(revision) {
  const output = execFileSync("git", ["diff", "--name-status", "-M", "-z", revision], { cwd: ROOT, encoding: "utf8", maxBuffer: 1 << 28 });
  const fields = output.split("\0");
  const sources = {};
  for (let index = 0; index < fields.length; ) {
    const status = fields[index];
    if (status.startsWith("R")) {
      sources[fields[index + 2]] = fields[index + 1];
      index += 3;
    } else if (status.startsWith("C")) {
      index += 3;
    } else {
      index += 2;
    }
  }
  return sources;
}

function baselineRevision() {
  const revision = execFileSync("git", ["log", "-1", "--format=%H", "--", BASELINE], { cwd: ROOT, encoding: "utf8" }).trim();
  return revision === "" ? "HEAD" : revision;
}

function sorted(counts) {
  return Object.fromEntries(Object.keys(counts).sort().map((key) => [key, counts[key]]));
}

function main(argv) {
  const current = scan();
  const seeded = readBaseline();
  if (seeded === null && argv.includes("--write")) {
    writeFileSync(resolve(ROOT, BASELINE), `${JSON.stringify(sorted(current), null, 2)}\n`);
    process.stdout.write(`seeded baseline: ${Object.keys(current).length} files\n`);
    return;
  }
  if (seeded === null) {
    process.stderr.write(`missing ${BASELINE}\n`);
    process.exitCode = 1;
    return;
  }
  const baseline = seeded;
  const baseIndex = argv.indexOf("--base");
  if (baseIndex >= 0) {
    const previous = baseBaseline(argv[baseIndex + 1]);
    if (previous !== null) {
      const sources = renamedFrom(argv[baseIndex + 1]);
      const before = (path) => previous[path] ?? previous[sources[path]] ?? 0;
      const raised = Object.entries(baseline)
        .filter(([path, count]) => count > before(path))
        .map(([path, count]) => `${path}: baseline ${count}, was ${before(path)}`);
      if (raised.length > 0) {
        process.stderr.write(`the old-name baseline may only shrink:\n${raised.join("\n")}\n`);
        process.exitCode = 1;
        return;
      }
    }
  }
  const grown = [];
  const stale = [];
  const moved = argv.includes("--write") ? renamedFrom(baseIndex >= 0 ? argv[baseIndex + 1] : baselineRevision()) : {};
  for (const [path, count] of Object.entries(current)) {
    const allowed = baseline[path] ?? baseline[moved[path]] ?? 0;
    if (count > allowed) grown.push(`${path}: ${count} old names, baseline ${allowed}`);
  }
  for (const [path, count] of Object.entries(baseline)) {
    const now = current[path] ?? 0;
    if (now < count) stale.push(`${path}: ${now} old names, baseline ${count}`);
  }
  const total = Object.values(current).reduce((sum, count) => sum + count, 0);
  if (grown.length > 0) {
    process.stderr.write(`old project names added; use oxap, OXAP and Oxap instead:\n${grown.join("\n")}\n`);
    process.exitCode = 1;
    return;
  }
  if (argv.includes("--write")) {
    writeFileSync(resolve(ROOT, BASELINE), `${JSON.stringify(sorted(current), null, 2)}\n`);
    process.stdout.write(`baseline: ${Object.keys(current).length} files, ${total} old names\n`);
    return;
  }
  if (stale.length > 0) {
    process.stderr.write(`baseline is above the tree; run node scripts/check-old-names.mjs --write:\n${stale.join("\n")}\n`);
    process.exitCode = 1;
    return;
  }
  process.stdout.write(`old names: ${Object.keys(current).length} files, ${total} names, none added\n`);
}

if (process.argv[1] && import.meta.url === pathToFileURL(realpathSync(process.argv[1])).href) main(process.argv.slice(2));
