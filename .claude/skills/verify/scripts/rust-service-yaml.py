import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[4]
SYNTAX = re.compile(r'line \d+, column \d+: [^\n]*')

YAML = [
    '{"agent":{},"agent":{}}',
    'provider:\n  stdio: raw\n  "stdio": raw',
    'provider: {stdio: raw, stdio: raw}',
    'provider: &p {stdio: raw}',
    'provider: *p',
    'provider: !custom {stdio: raw}',
    'provider: {<<: {stdio: raw}}',
    'provider: |\n  stdio: raw',
    'provider: >\n  raw',
    'provider: {stdio: raw}\n---\nprovider: {stdio: raw}',
    'provider: {stdio: raw}\n...\nextra',
    '  provider: {stdio: raw}',
    'provider:\n\tstdio: raw',
    'provider: {stdio: "raw}',
    'provider: {stdio: "\\q"}',
    'provider: {true: raw}',
    'provider: {7: raw}',
    'provider: {stdio:raw}',
    'provider: {stdio: raw',
    'provider: [raw, [x]',
    'provider: {stdio: ra{w}',
    'provider: raw raw: x',
    'agent: {park_after: 99999999999999999999}',
    'agent:\n  park_after: -99999999999999999999 # far\n',
    'agent: {99999999999999999999: x}',
    'agent:\r stdio: raw',
    'agent: {stdio: "\x01"}',
    'agent:\n  - a\n  -b: c\n  - d: [1, {e: f}]\n',
    "agent: {stdio: 'it''s', adapters: {'a b': {type: memory}}}",
    '---\n# only a comment\n...\n',
    '',
    'agent: {stdio: multi_session, adapters: {memory: {agent_config: ' + '[' * 70 + '0' + ']' * 70 + '}}}',
]


def block(value, indent=0):
    lines = []
    for name, child in value.items():
        if isinstance(child, dict) and child:
            lines.append(f'{" " * indent}{name}:')
            lines.extend(block(child, indent + 2))
        else:
            lines.append(f'{" " * indent}{name}: {json.dumps(child)} # {name}')
    return lines


def shared():
    testdata = ROOT / 'go/validation/testdata'
    for document in json.loads((testdata / 'service-valid.json').read_text()):
        yield '\n'.join(block(document)) + '\n'
    for case in json.loads((testdata / 'service-invalid.json').read_text()):
        yield '\n'.join(block(case['config'])) + '\n'


def refusal(binary, document):
    with tempfile.TemporaryDirectory(prefix='rust-service-yaml-') as temp:
        root = Path(temp)
        config = root / 'service.yaml'
        config.write_text(document)
        env = {'HOME': str(root), 'PATH': os.defpath, 'OXAP_KEYCHAIN_SERVICE': f'oxap-verify-{root.name}'}
        try:
            result = subprocess.run([binary, 'serve', '--config', str(config)], cwd=root, env=env,
                                    stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=3)
        except subprocess.TimeoutExpired:
            return 'serving', None, ''
        syntax = SYNTAX.search(result.stderr)
        return result.returncode, syntax.group(0) if syntax else None, result.stderr.strip()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('zig', type=lambda path: str(Path(path).resolve()))
    parser.add_argument('rust', type=lambda path: str(Path(path).resolve()))
    args = parser.parse_args()
    compared = 0
    for document in [*YAML, *shared()]:
        zig, rust = refusal(args.zig, document), refusal(args.rust, document)
        assert zig[1] == rust[1], (document, zig, rust)
        compared += 1
        print(f'{zig[1] or "no syntax refusal"} | zig exit {zig[0]} | rust exit {rust[0]}')
    print(f'PASS: {compared} YAML documents refused at the same place or read by both')


main()
