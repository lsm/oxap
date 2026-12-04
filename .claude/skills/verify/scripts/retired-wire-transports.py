import argparse
import http.client
import json
import os
from pathlib import Path
import select
import socket
import subprocess
import sys
import tempfile
import time
import uuid

AGENT = 'oxap.agent-control-core'
PROVIDER = 'oxap.model-provider-core'
RETIRED = {'protocol': 'open-agent-protocol', 'version': '0.1'}
failures = []


def expect(label, ok, detail):
    print(('PASS ' if ok else 'FAIL ') + label + ': ' + json.dumps(detail)[:300])
    if not ok:
        failures.append(label)


def current(kind, ident, payload):
    return {'protocol': 'oxap', 'version': '0.2', 'profile': AGENT, 'type': kind, 'id': ident, 'payload': payload}


class Lines:
    def __init__(self, command, env, root):
        self.process = subprocess.Popen(command, cwd=root, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                        stderr=subprocess.DEVNULL, bufsize=0)

    def ask(self, value, match):
        self.process.stdin.write((json.dumps(value) + '\n').encode())
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            if not select.select([self.process.stdout], [], [], 1)[0]:
                continue
            line = self.process.stdout.readline()
            if not line:
                return None
            answer = json.loads(line)
            if match(answer):
                return answer
        return None

    def close(self):
        self.process.stdin.close()
        try:
            self.process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()
        return self.process.returncode


class Listening:
    def __init__(self, command, env, root, port):
        self.port = port
        self.process = subprocess.Popen(command, cwd=root, env=env, stdin=subprocess.DEVNULL,
                                        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        deadline = time.monotonic() + 30
        while True:
            try:
                socket.create_connection(('127.0.0.1', port), timeout=1).close()
                return
            except OSError:
                assert time.monotonic() < deadline and self.process.poll() is None, f'{command[0]} did not listen'
                time.sleep(0.05)

    def post(self, path, value):
        connection = http.client.HTTPConnection('127.0.0.1', self.port, timeout=15)
        connection.request('POST', path, json.dumps(value), {'Content-Type': 'application/json'})
        response = connection.getresponse()
        body = response.read()
        connection.close()
        return response.status, response.getheader('Content-Type'), json.loads(body) if body else None

    def close(self):
        self.process.terminate()
        try:
            self.process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()


def free_port():
    with socket.socket() as probe:
        probe.bind(('127.0.0.1', 0))
        return probe.getsockname()[1]


def refusal(envelope, profile, kind, reply_to):
    envelope = envelope or {}
    return {'protocol': envelope.get('protocol'), 'version': envelope.get('version'), 'profile': envelope.get('profile'),
            'type': envelope.get('type'), 'in_reply_to': envelope.get('in_reply_to'),
            'fresh_id': bool(envelope.get('id')) and envelope.get('id') != reply_to,
            'code': envelope.get('payload', {}).get('error', {}).get('code')} == {
        'protocol': 'oxap', 'version': '0.2', 'profile': profile, 'type': kind, 'in_reply_to': reply_to,
        'fresh_id': True, 'code': 'unsupported_version'}


def hub_command(name, binary, root, binding):
    if name != 'zig':
        return [binary, 'serve', *binding]
    config = root / f'zig-{binding[0].strip("-")}.json'
    agent = {'stdio': 'multi_session'} if binding == ['--stdio'] else {'http': binding[0].split('=', 1)[1]}
    config.write_text(json.dumps({'agent': {**agent, 'adapters': {'memory': {'type': 'memory'}}}}))
    return [binary, 'serve', '--config', str(config)]


def hub_stdio(name, binary, env, root):
    hub = Lines(hub_command(name, binary, root, ['--stdio']), env, root)
    retired = {**RETIRED, 'profile': 7, 'type': 'session.open.request', 'payload': {'session_id': 'old'}}
    answer = hub.ask({'id': 7, 'op': 'open', 'adapter': 'memory', 'request': retired},
                     lambda a: a.get('id') == 7 and 'event' not in a)
    expect(f'{name} hub stdio: retired nested request refused on the outer id',
           answer is not None and answer.get('ok') is False and answer.get('result') is None
           and answer.get('error', {}).get('code') == 'unsupported_version' and set(answer) == {'id', 'ok', 'result', 'error'},
           answer)
    answer = hub.ask({'id': 8, 'op': 'open', 'adapter': 'memory',
                      'request': current('session.open.request', 'open-1', {'session_id': 'fresh'})},
                     lambda a: a.get('id') == 8 and 'event' not in a)
    expect(f'{name} hub stdio: the connection keeps serving', answer is not None and answer.get('ok') is True, answer)
    hub.close()


def hub_http(name, binary, env, root):
    port = free_port()
    hub = Listening(hub_command(name, binary, root, [f'--addr=127.0.0.1:{port}']), env, root, port)
    try:
        status, media, body = hub.post('/adapters/memory/sessions', {**RETIRED, 'type': 'session.open.request',
                                                                      'id': 'old-1', 'payload': {'session_id': 'old'}})
        expect(f'{name} hub HTTP: retired request with an id refused 400 in the current envelope',
               status == 400 and (media or '').startswith('application/json')
               and refusal(body, AGENT, 'error.response', 'old-1'), {'status': status, 'body': body})
        status, _, body = hub.post('/adapters/memory/sessions', {**RETIRED, 'type': 'session.open.request',
                                                                 'payload': {'session_id': 'old'}})
        expect(f'{name} hub HTTP: retired request without an id falls to schema_invalid',
               status == 400 and (body or {}).get('payload', {}).get('error', {}).get('code') == 'schema_invalid',
               {'status': status, 'body': body})
        status, _, body = hub.post('/adapters/memory/sessions', current('session.open.request', 'open-1', {'session_id': 'fresh'}))
        expect(f'{name} hub HTTP: a current open still succeeds', status == 200, {'status': status, 'type': (body or {}).get('type')})
    finally:
        hub.close()


def provider_error(envelope, reply_to):
    envelope = envelope or {}
    payload = envelope.get('payload', {})
    return (envelope.get('protocol'), envelope.get('version'), envelope.get('profile'), envelope.get('type'),
            envelope.get('in_reply_to'), payload.get('error', {}).get('code'), payload.get('protocol_versions')) == (
        'oxap', '0.2', PROVIDER, 'error', reply_to, 'unsupported_version', ['0.2'])


def provider(binary, env, root):
    config = root / 'provider.json'
    command = [binary, 'serve', '--config', str(config)]
    retired = {**RETIRED, 'profile': 'open-agent-protocol.model-provider-core', 'type': 'provider.describe.request',
               'id': 'old-p', 'payload': {}}
    config.write_text(json.dumps({'provider': {'stdio': 'raw'}}))
    served = Lines(command, env, root)
    answer = served.ask(retired, lambda a: a.get('in_reply_to') == 'old-p')
    expect('zig provider stdio: retired request refused unsupported_version', provider_error(answer, 'old-p'), answer)
    served.close()

    port = free_port()
    config.write_text(json.dumps({'provider': {'http': f'127.0.0.1:{port}'}}))
    listening = Listening(command, env, root, port)
    try:
        status, media, body = listening.post('/oxap/v0.1/provider', retired)
        expect('zig provider HTTP: retired request refused 200 with one unary error envelope',
               status == 200 and (media or '').startswith('application/json') and provider_error(body, 'old-p'),
               {'status': status, 'body': body})
    finally:
        listening.close()

    config.write_text(json.dumps({
        'agent': {'stdio': 'raw', 'adapter': 'memory', 'adapters': {'memory': {'type': 'memory'}}},
        'provider': {'stdio': 'raw'},
    }))
    composed = Lines(command, env, root)
    answer = composed.ask(retired, lambda a: a.get('in_reply_to') == 'old-p')
    expect('zig composed stdio: retired provider spelling answered by the provider', provider_error(answer, 'old-p'), answer)
    answer = composed.ask({**RETIRED, 'profile': 'open-agent-protocol.agent-control-core', 'type': 'capabilities.request',
                           'id': 'old-a', 'payload': {}}, lambda a: a.get('in_reply_to') == 'old-a')
    expect('zig composed stdio: retired agent spelling answered by agent control',
           refusal(answer, AGENT, 'error.response', 'old-a'), answer)
    composed.close()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--goxap', required=True)
    parser.add_argument('--rust-hub', required=True)
    parser.add_argument('--oxap', required=True)
    args = parser.parse_args()
    service = 'oxap-verify-' + str(uuid.uuid4())
    with tempfile.TemporaryDirectory(prefix='retired-wire-transports-') as temp:
        root = Path(temp)
        (root / 'home').mkdir()
        env = {'HOME': str(root / 'home'), 'PATH': os.defpath, 'NODE_ENV': 'test', 'TMPDIR': str(root),
               'XDG_DATA_HOME': str(root / 'data'), 'XDG_CONFIG_HOME': str(root / 'config'),
               'OXAP_KEYCHAIN_SERVICE': service}
        try:
            for name, binary in [('go', args.goxap), ('rust', args.rust_hub), ('zig', args.oxap)]:
                binary = str(Path(binary).resolve())
                hub_stdio(name, binary, env, root)
                hub_http(name, binary, env, root)
            provider(str(Path(args.oxap).resolve()), env, root)
        finally:
            if sys.platform == 'darwin':
                subprocess.run(['security', 'delete-generic-password', '-s', service], capture_output=True)
    print(f'{len(failures)} failure(s)')
    sys.exit(1 if failures else 0)


if __name__ == '__main__':
    main()
