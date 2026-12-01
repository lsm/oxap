import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

PROTOCOL = 'oxap'
VERSION = '0.2'
AGENT = PROTOCOL + '.agent-control-core'
PROVIDER = PROTOCOL + '.model-provider-core'


def frame(profile, kind, ident, payload, protocol=PROTOCOL, version=VERSION):
    return {'protocol': protocol, 'version': version, 'profile': profile, 'type': kind, 'id': ident, 'payload': payload}


def initialize(ident, versions):
    return frame(AGENT, 'protocol.initialize.request', ident, {
        'participant': {'id': 'verify', 'name': 'verify'}, 'protocol_versions': versions, 'profiles': [AGENT]})


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('binary', type=lambda path: str(Path(path).resolve()))
    args = parser.parse_args()
    requests = [
        initialize('init-ok', [VERSION]),
        initialize('init-old', ['9.9']),
        frame(PROVIDER, 'provider.models.list.request', 'models', {}),
        frame(AGENT, 'capabilities.request', 'wrong-protocol', {}, protocol='not-' + PROTOCOL),
        frame(AGENT, 'capabilities.request', 'old-version', {}, version='0.1'),
    ]
    with tempfile.TemporaryDirectory(prefix='protocol-identity-') as temp:
        root = Path(temp)
        (root / 'home').mkdir()
        config = root / 'server.json'
        config.write_text(json.dumps({'agent': {'stdio': 'raw', 'adapter': 'memory', 'adapters': {'memory': {'type': 'memory'}}},
                                      'provider': {'stdio': 'raw'}}))
        env = {'HOME': str(root / 'home'), 'PATH': os.defpath, 'NODE_ENV': 'test',
               'XDG_DATA_HOME': str(root / 'data'), 'XDG_CONFIG_HOME': str(root / 'config')}
        result = subprocess.run([args.binary, 'serve', '--config', str(config)], cwd=root, env=env, capture_output=True,
                                text=True, timeout=30, input=''.join(json.dumps(r) + '\n' for r in requests))
    print(f'serve exited {result.returncode}')
    replies = {}
    for line in result.stdout.splitlines():
        reply = json.loads(line)
        if reply.get('in_reply_to'):
            replies[reply['in_reply_to']] = reply
    failures = []

    def expect(label, ok, detail):
        print(('PASS ' if ok else 'FAIL ') + label + ': ' + json.dumps(detail)[:300])
        if not ok:
            failures.append(label)

    for ident, profile, kind in [('init-ok', AGENT, 'protocol.initialize.response'),
                                 ('models', PROVIDER, 'provider.models.list.response')]:
        reply = replies.get(ident, {})
        expect(ident, (reply.get('protocol'), reply.get('version'), reply.get('profile'), reply.get('type'))
               == (PROTOCOL, VERSION, profile, kind), {k: reply.get(k) for k in ('protocol', 'version', 'profile', 'type')})
    old = replies.get('init-old', {})
    message = old.get('payload', {}).get('error', {}).get('message')
    expect('init-old', message == f'this endpoint serves {PROTOCOL} {VERSION} agent-control-core only', message)
    wrong = replies.get('wrong-protocol', {})
    message = wrong.get('payload', {}).get('error', {}).get('message')
    expect('wrong-protocol', message == f'envelope protocol is not {PROTOCOL}', message or result.stderr.strip())
    old_version = replies.get('old-version', {})
    error = old_version.get('payload', {}).get('error', {})
    expect('old-version', (old_version.get('version'), error.get('code')) == (VERSION, 'unsupported_version'),
           {'version': old_version.get('version'), 'error': error})
    print(f'{len(failures)} failure(s) across 5 checks')
    sys.exit(1 if failures else 0)


if __name__ == '__main__':
    main()
