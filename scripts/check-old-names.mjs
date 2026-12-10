#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

const ROOT = execFileSync("git", ["rev-parse", "--show-toplevel"], { encoding: "utf8" }).trim();
const BASELINE = "scripts/old-names-baseline.json";
const EXEMPT = new Set([BASELINE, "CHANGELOG.md", "docs/install.md"]);
const COMPARE_TO_BASE = ["fixtures/adapters/", "research/"];
const INSENSITIVE = /oapx|makai|open[\s_-]?agent[\s_-]?protocol|goap|(?<![A-Za-z])oap/gi;
const CAMEL = /(?<=[a-z0-9])(?:Oap|OAP)/g;

export function countOldNames(text) {
  return (text.match(INSENSITIVE) ?? []).length + (text.match(CAMEL) ?? []).length;
}

function trackedFiles() {
  return execFileSync("git", ["ls-files", "-z"], { cwd: ROOT, encoding: "utf8", maxBuffer: 1 << 28 })
    .split("\0")
    .filter((path) => path.length > 0 && !EXEMPT.has(path) && !path.startsWith("decisions/"));
}

function countFile(path, bytes) {
  return countOldNames(path) + (bytes.subarray(0, 8000).includes(0) ? 0 : countOldNames(bytes.toString("utf8")));
}

function scan() {
  const counts = {};
  for (const path of trackedFiles()) {
    let bytes;
    try {
      bytes = readFileSync(resolve(ROOT, path));
    } catch {
      bytes = Buffer.alloc(0);
    }
    const count = countFile(path, bytes);
    if (count > 0) counts[path] = count;
  }
  return counts;
}

function compareToBase(path) {
  return COMPARE_TO_BASE.some((prefix) => path.startsWith(prefix));
}

function historicalGrowth(current, revision, sources) {
  const changed = execFileSync("git", ["diff", "--name-only", "--no-renames", "-z", revision, "--", ...COMPARE_TO_BASE], {
    cwd: ROOT, encoding: "utf8", maxBuffer: 1 << 28,
  }).split("\0");
  const baseBlobs = new Map(execFileSync("git", ["ls-tree", "-r", "-z", "--format=%(objectname)%x09%(path)", revision, "--", ...COMPARE_TO_BASE], {
    cwd: ROOT, encoding: "utf8", maxBuffer: 1 << 28,
  }).split("\0").filter(Boolean).map((entry) => {
    const separator = entry.indexOf("\t");
    return [entry.slice(separator + 1), entry.slice(0, separator)];
  }));
  const corpusBlobs = new Set([...baseBlobs].filter(([path]) => path.startsWith("fixtures/adapters/")).map(([, blob]) => blob));
  const grown = [];
  for (const path of changed) {
    const count = current[path] ?? 0;
    if (count === 0) continue;
    const source = sources[path] ?? path;
    const blob = baseBlobs.get(source);
    const before = blob
      ? countFile(source, execFileSync("git", ["cat-file", "blob", blob], { cwd: ROOT, maxBuffer: 1 << 28 }))
      : 0;
    if (count <= before) continue;
    if (!blob && path.startsWith("fixtures/adapters/") && countOldNames(path) === 0) {
      const candidate = execFileSync("git", ["hash-object", "--stdin"], {
        cwd: ROOT, input: readFileSync(resolve(ROOT, path)), encoding: "utf8",
      }).trim();
      if (corpusBlobs.has(candidate)) continue;
    }
    grown.push(`${path}: ${count} old names, base ${before}`);
  }
  return grown;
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
  const observed = scan();
  const current = Object.fromEntries(Object.entries(observed).filter(([path]) => !compareToBase(path)));
  const seeded = readBaseline();
  const baseIndex = argv.indexOf("--base");
  const revision = baseIndex >= 0 ? argv[baseIndex + 1] : "HEAD";
  const sources = renamedFrom(revision);
  const grown = historicalGrowth(observed, revision, sources);
  if (grown.length > 0) {
    process.stderr.write(`old project names added; use oxap, OXAP and Oxap instead:\n${grown.join("\n")}\n`);
    process.exitCode = 1;
    return;
  }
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
  if (baseIndex >= 0) {
    const previous = baseBaseline(revision);
    if (previous !== null) {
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
  const stale = [];
  const moved = argv.includes("--write") ? (baseIndex >= 0 ? sources : renamedFrom(baselineRevision())) : {};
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
