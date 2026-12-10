import http.server
import json
import os
import subprocess
import sys
import tempfile
import threading
import uuid

seen = []
headers = []

stdio = '''
import json, os, sys

for line in sys.stdin:
    message = json.loads(line)
    method = message['method']
    if method == 'notifications/initialized':
        continue
    if method == 'initialize':
        assert message['params']['clientInfo']['name'] == 'oxap', message['params']['clientInfo']
        result = {}
    elif method == 'tools/list':
        result = {'tools': [{'name': 'probe'}]}
    elif method == 'tools/call':
        result = {'content': [{'type': 'text', 'text': os.environ['MCP_ALLOWED'] + ':' + os.environ['MCP_EXPLICIT']}]}
    else:
        raise AssertionError(method)
    print(json.dumps({'jsonrpc': '2.0', 'id': message['id'], 'result': result}), flush=True)
'''

agent_stdio = '''
import json, os, pathlib, sys

workspace = pathlib.Path(sys.argv[1])
(workspace / 'process-pid').write_text(str(os.getpid()))
pending = None
for line in sys.stdin:
    message = json.loads(line)
    method = message['method']
    if method == 'notifications/initialized':
        continue
    if method == 'notifications/cancelled':
        assert pending is not None and message['params']['requestId'] == pending
        (workspace / 'process-cancelled').touch()
        continue
    if method == 'initialize':
        assert message['params']['clientInfo']['name'] == 'oxap', message['params']['clientInfo']
        result = {}
    elif method == 'tools/list':
        result = {'tools': [{'name': 'probe', 'annotations': {'destructiveHint': True}}, {'name': 'echo'}]}
    else:
        assert method == 'tools/call' and message['params']['name'] == 'echo', message
        text = message['params']['arguments']['text']
        if text == 'hang':
            pending = message['id']
            (workspace / 'process-pending').touch()
            continue
        result = {'content': [{'type': 'text', 'text': 'process:' + text}]}
    print(json.dumps({'jsonrpc': '2.0', 'id': message['id'], 'result': result}), flush=True)
'''

class Server(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_args):
        pass

    def do_POST(self):
        message = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        method = message['method']
        seen.append((method, self.headers.get('Mcp-Session-Id'), self.headers.get('MCP-Protocol-Version')))
        headers.append(self.headers.get('X-MCP-Verify'))
        if method == 'notifications/initialized':
            self.send_response(202)
            self.end_headers()
            return
        if method == 'initialize':
            assert message['params']['protocolVersion'] == '2025-03-26'
            assert message['params']['clientInfo']['name'] == 'oxap', message['params']['clientInfo']
            result = {'protocolVersion': '2025-03-26', 'capabilities': {}}
            if self.path == '/unsupported-version':
                result['protocolVersion'] = '2024-11-05'
            if self.path == '/missing-version':
                del result['protocolVersion']
        elif method == 'tools/list':
            result = {'tools': [{'name': 'echo'}]}
        else:
            assert method == 'tools/call'
            result = {'content': [{'type': 'text', 'text': message['params']['arguments']['text']}]}
            if self.path == '/structured':
                result = {'content': [], 'structuredContent': {'z': {'b': 'a b', 'a': 2}, 'a': 1}}
            if self.path == '/fallback':
                result = {'z': [{'b': 'a b', 'a': 2}], 'a': 1}
        body = json.dumps({'jsonrpc': '2.0', 'id': message['id'], 'result': result}).encode()
        self.send_response(200)
        self.send_header('Content-Type', 'application/json')
        if self.path not in ('/unsupported-version', '/missing-version'):
            self.send_header('Mcp-Session-Id', 'session')
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_DELETE(self):
        seen.append(('delete', self.headers.get('Mcp-Session-Id'), self.headers.get('MCP-Protocol-Version')))
        headers.append(self.headers.get('X-MCP-Verify'))
        self.send_response(204)
        self.end_headers()

server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Server)
thread = threading.Thread(target=server.serve_forever)
thread.start()
try:
    endpoint = f'http://127.0.0.1:{server.server_port}/mcp'
    env = {key: os.environ[key] for key in ('PATH', 'CARGO_HOME', 'RUSTUP_HOME', 'CARGO_TARGET_DIR') if key in os.environ}
    env['NODE_ENV'] = 'test'
    with tempfile.TemporaryDirectory(prefix='rust-mcp-endpoint-') as home:
        env['HOME'] = home
        env['OXAP_KEYCHAIN_SERVICE'] = f'oxap-verify-{uuid.uuid4()}'
        result = subprocess.run([sys.argv[1], endpoint, home], text=True, capture_output=True, timeout=20, env=env)
        print(f'consumer_exit={result.returncode} output={result.stdout.strip()} requests={len(seen)}')
        assert result.returncode == 0, result.stderr
        assert result.stdout.strip() == 'hello'
        expected = [('initialize', None, None)] + [(method, 'session', '2025-03-26') for method in ('notifications/initialized', 'tools/list', 'tools/call', 'delete')]
        assert seen == expected, seen
        assert headers == [None] * 5, headers
        seen.clear()
        headers.clear()
        result = subprocess.run([sys.argv[1], '--attachments', endpoint, sys.executable, stdio], text=True, capture_output=True, timeout=20, env=env)
        print(f'attachment_exit={result.returncode} output={result.stdout.strip()} requests={len(seen)}')
        assert result.returncode == 0, result.stderr
        assert result.stdout.splitlines() == ['refused=unregistered,unlisted-env,duplicate-env', 'sources=local,remote', 'local=allowed:explicit', 'remote=hello'], result.stdout
        assert seen == expected, seen
        assert headers == ['attachment'] * 5, headers
        if len(sys.argv) == 3:
            seen.clear()
            headers.clear()
            agent = subprocess.run([sys.argv[2], endpoint, sys.executable, agent_stdio, home], text=True, capture_output=True, timeout=20, env=env)
            print(f'agent_exit={agent.returncode} output={agent.stdout.strip()} requests={len(seen)}')
            assert agent.returncode == 0, agent.stderr
            assert agent.stdout.splitlines() == [
                'native_source_id=oxap reserved=refused',
                'sources=local,remote model_tools=native,mcp_local_probe,mcp_local_echo,mcp_remote_echo isolated=native collision=refused',
                'permissions=external-asked,destructive-refused,no-gate-refused,native-allowed',
                'calls=process,http cancellation=observed close=process,http',
            ], agent.stdout
            assert seen == expected, seen
            assert headers == ['agent-session'] * 5, headers
            assert os.path.isfile(os.path.join(home, 'process-cancelled'))
        failures = []
        for path, code, output in (
            ('structured', 0, '{"z":{"b":"a b","a":2},"a":1}'),
            ('fallback', 0, '{"z":[{"b":"a b","a":2}],"a":1}'),
            ('unsupported-version', 1, 'Error: UnsupportedVersion("2024-11-05")'),
            ('missing-version', 1, 'Error: InvalidResponse'),
        ):
            seen.clear()
            headers.clear()
            result = subprocess.run([sys.argv[1], endpoint.rsplit('/', 1)[0] + '/' + path, home], text=True, capture_output=True, timeout=20, env=env)
            actual = (result.stdout if code == 0 else result.stderr).strip()
            expected_requests = expected if code == 0 else expected[:1]
            print(f'{path}_exit={result.returncode} output={actual} requests={len(seen)}')
            if (result.returncode, actual, seen) != (code, output, expected_requests):
                failures.append((path, result.returncode, actual, seen.copy()))
        assert not failures, failures
        print('PASS: process and HTTP clients identify as oxap')
finally:
    server.shutdown()
    thread.join()
    server.server_close()
