import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { test } from 'node:test';
import { schemaPrecisionCases } from './fixtures/schema-precision-consumer.js';
import { authSchemaPrecisionCases } from './fixtures/auth-schema-precision-consumer.js';
import { sessionControlSchemaCases } from './fixtures/session-control-schema-consumer.js';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '../..');

test('public client declarations enforce transport and shutdown cardinality and core payloads', async (t) => {
  const temporary = mkdtempSync(join(tmpdir(), 'oxap-ts-schema-precision-'));
  t.after(() => rmSync(temporary, { recursive: true, force: true }));
  const evidence = process.env.OXAP_TS_SCHEMA_PRECISION_OUTPUT;
  const consumer = join(temporary, 'consumer');
  mkdirSync(consumer);
  writeFileSync(join(consumer, 'package.json'), JSON.stringify({ private: true, type: 'module' }));
  const run = (command: string, args: string[], cwd: string) => {
    const result = spawnSync(command, args, { cwd, encoding: 'utf8', timeout: 60000 });
    assert.ifError(result.error);
    return result;
  };
  const packed = run('npm', ['pack', '--ignore-scripts', '--json', '--pack-destination', temporary], root);
  assert.equal(packed.status, 0, packed.stdout + packed.stderr);
  const filename = (JSON.parse(packed.stdout) as { filename: string }[])[0]?.filename;
  assert.ok(filename);
  const installed = run('npm', ['install', '--offline', '--ignore-scripts', '--no-audit', '--no-fund', '--package-lock=false', join(temporary, filename)], consumer);
  assert.equal(installed.status, 0, installed.stdout + installed.stderr);
  const results: { name: string; expected: boolean; exit: number | null; diagnostics: string; wire?: unknown }[] = [];
  for (const sample of [...schemaPrecisionCases, ...authSchemaPrecisionCases, ...sessionControlSchemaCases]) {
    await t.test(sample.name, () => {
      const source = join(consumer, 'consumer.ts');
      writeFileSync(source, `import type { FeatureSupport, EndpointShutdownResponse, ShutdownRun, ShutdownQueuedRun } from '@oxap/client';\n${sample.source}`);
      const emitted = 'wire' in sample && sample.wire;
      const compiledDirectory = join(consumer, 'compiled');
      rmSync(compiledDirectory, { recursive: true, force: true });
      const compiled = run(process.execPath, [join(root, 'node_modules/typescript/bin/tsc'),
        ...(emitted ? ['--outDir', compiledDirectory, '--noEmitOnError'] : ['--noEmit']), '--strict', '--noUncheckedIndexedAccess', '--skipLibCheck',
        '--module', 'NodeNext', '--moduleResolution', 'NodeNext', '--target', 'ES2022',
        '--types', 'node', '--typeRoots', join(root, 'node_modules/@types'), source], consumer);
      const diagnostics = compiled.stdout + compiled.stderr;
      let wire: unknown;
      if (emitted && compiled.status === 0) {
        const executed = run(process.execPath, [join(compiledDirectory, 'consumer.js')], consumer);
        assert.equal(executed.status, 0, executed.stdout + executed.stderr);
        wire = JSON.parse(executed.stdout) as unknown;
      }
      results.push({ name: sample.name, expected: sample.accepts, exit: compiled.status, diagnostics, wire });
      if (evidence) {
        mkdirSync(evidence, { recursive: true });
        copyFileSync(source, join(evidence, `${sample.name}.ts`));
        writeFileSync(join(evidence, `${sample.name}.txt`), diagnostics);
        if (wire !== undefined) writeFileSync(join(evidence, `${sample.name}.trace.json`), JSON.stringify(wire, null, 2) + '\n');
        writeFileSync(join(evidence, 'results.json'), JSON.stringify(results, null, 2) + '\n');
      }
      t.diagnostic(`${sample.name}: public tsc exit ${compiled.status}`);
      if (sample.accepts) {
        assert.equal(compiled.status, 0, diagnostics);
      } else {
        assert.equal(compiled.status, emitted ? 1 : 2, `invalid consumer compiled or failed unexpectedly: ${diagnostics}`);
        const errors = diagnostics.split('\n').filter((line) => line.includes('error TS'));
        assert.equal(errors.length, 1, diagnostics);
        const diagnostic = 'diagnostic' in sample ? sample.diagnostic : 'TS2322';
        assert.match(errors[0] ?? '', new RegExp(`consumer\\.ts\\(\\d+,\\d+\\): error ${diagnostic}:`));
      }
    });
  }
});
