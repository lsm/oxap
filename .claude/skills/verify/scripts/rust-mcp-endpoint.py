import http.server
import json
import os
import subprocess
import sys
import tempfile
import threading
import uuid

seen = []

class Server(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_args):
        pass

    def do_POST(self):
        message = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        method = message['method']
        seen.append((method, self.headers.get('Mcp-Session-Id'), self.headers.get('MCP-Protocol-Version')))
        if method == 'notifications/initialized':
            self.send_response(202)
            self.end_headers()
            return
        if method == 'initialize':
            assert message['params']['protocolVersion'] == '2025-03-26'
            result = {'protocolVersion': '2025-03-26', 'capabilities': {}}
        elif method == 'tools/list':
            result = {'tools': [{'name': 'echo'}]}
        else:
            assert method == 'tools/call'
            result = {'content': [{'type': 'text', 'text': message['params']['arguments']['text']}]}
        body = json.dumps({'jsonrpc': '2.0', 'id': message['id'], 'result': result}).encode()
        self.send_response(200)
        self.send_header('Content-Type', 'application/json')
        self.send_header('Mcp-Session-Id', 'session')
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_DELETE(self):
        seen.append(('delete', self.headers.get('Mcp-Session-Id'), self.headers.get('MCP-Protocol-Version')))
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
        env['OXAP_KEYCHAIN_SERVICE'] = f'oap-verify-{uuid.uuid4()}'
        result = subprocess.run([sys.argv[1], endpoint, home], text=True, capture_output=True, timeout=20, env=env)
    print(f'consumer_exit={result.returncode} output={result.stdout.strip()} requests={len(seen)}')
    assert result.returncode == 0, result.stderr
    assert result.stdout.strip() == 'hello'
    assert seen == [('initialize', None, None)] + [(method, 'session', '2025-03-26') for method in ('notifications/initialized', 'tools/list', 'tools/call', 'delete')], seen
    print('PASS')
finally:
    server.shutdown()
    thread.join()
    server.server_close()
