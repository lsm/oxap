#!/usr/bin/env python3
"""Verify stored MCP OAuth through the Rust bridge on macOS."""

import http.server
import importlib.util
import json
from pathlib import Path
import selectors
import subprocess
import sys
import tempfile
import threading
import urllib.parse
import urllib.request
import uuid


def main():
    binary = str(Path(sys.argv[1]).resolve())
    source = Path(__file__).with_name('oapx-mcp-oauth-login.py')
    spec = importlib.util.spec_from_file_location('oauth_fixture', source)
    oauth = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(oauth)
    fixture = oauth.Server
    fixture.served = True

    class Server(fixture):
        close_rejections = 0
        closes = 0
        denied_refreshes = 0

        def do_DELETE(self):
            if not Server.close_rejections:
                Server.close_rejections += 1
                self.requests.append(('DELETE', self.path))
                self.reply(401, {})
                return
            super().do_DELETE()
            Server.closes += 1

        def do_POST(self):
            if self.path == '/token' and self.deny_refresh:
                payload = self.rfile.read(int(self.headers['Content-Length']))
                form = urllib.parse.parse_qs(payload.decode())
                assert form['grant_type'] == ['refresh_token']
                assert form['refresh_token'] == [f'fixture-refresh-{self.refreshes}']
                Server.denied_refreshes += 1
                self.reply(400, {'error': 'invalid_grant'})
                return
            super().do_POST()

    service = f'oap-verify-{uuid.uuid4()}'
    migration_service = f'oap-verify-{uuid.uuid4()}'
    with tempfile.TemporaryDirectory(prefix='rust-mcp-oauth-') as temporary:
        home = Path.home()
        profile = Path(temporary) / 'isolation.sb'
        profile.write_text(
            '(version 1) (allow default) (deny network*)\n'
            '(allow network-outbound (remote ip "localhost:*"))\n'
            '(allow network-bind (local ip "localhost:*"))\n'
            '(allow network-inbound (local ip "localhost:*"))\n'
            f'(deny file-read* (subpath {json.dumps(str(home / ".oxap"))}))\n'
        )
        env = {
            'PATH': '/usr/bin:/bin', 'HOME': str(home), 'TMPDIR': temporary,
            'NODE_ENV': 'test', 'OXAP_KEYCHAIN_SERVICE': service,
        }
        with http.server.ThreadingHTTPServer(('127.0.0.1', 0), Server) as server:
            server.origin = f'http://127.0.0.1:{server.server_port}'
            command = ['/usr/bin/sandbox-exec', '-f', str(profile), binary, server.origin + '/mcp']
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            signed_in = False
            migrated = False
            try:
                with subprocess.Popen(
                    command + ['--login', temporary], env=env, cwd=temporary, text=True,
                    stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                ) as login:
                    try:
                        with selectors.DefaultSelector() as readable:
                            readable.register(login.stdout, selectors.EVENT_READ)
                            assert readable.select(15), 'authorization URL timed out'
                            url = login.stdout.readline().strip()
                        assert url.startswith(server.origin + '/authorize?'), 'authorization URL missing'
                        with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(url, timeout=10) as browser:
                            assert browser.status == 200
                        status = login.wait(timeout=15)
                        assert status == 0, f'login exit={status}; {login.stderr.read().strip()}'
                        signed_in = True
                    finally:
                        if login.poll() is None:
                            login.kill()
                            login.wait()
                assert not (Path(temporary) / '.oxap' / 'auth.json').exists()
                for attempt in (1, 2):
                    fixture.ping_answered.clear()
                    result = subprocess.run(
                        command, env=env, cwd=temporary, capture_output=True,
                        text=True, timeout=20,
                    )
                    assert result.returncode == 0, f'bridge {attempt} exit={result.returncode}; {result.stderr.strip()}'
                    assert result.stdout.strip() == 'echoed:hello'
                    assert fixture.ping_answered.is_set()
                fixture.reject_open = True
                fixture.deny_refresh = True
                repeat = subprocess.run(
                    command + ['--repeat-discovery'], env=env, cwd=temporary,
                    capture_output=True, text=True, timeout=20,
                )
                print(f'login_exit={status}; bridge_exits=0,0; result=echoed:hello; '
                      f'refreshes={fixture.refreshes}; closes={Server.closes}; '
                      f'repeat_exit={repeat.returncode}; denied_refreshes={Server.denied_refreshes}')
                assert repeat.returncode == 0 and repeat.stdout.strip() == 'discovery_failures=2'
                assert (fixture.refreshes, Server.closes, Server.denied_refreshes) == (3, 2, 1)
                fixture.deny_refresh = False
                state = Path(temporary) / '.oxap'
                state.mkdir()
                endpoint = server.origin + '/mcp'
                (state / 'auth.json').write_text(json.dumps({f'mcp:{endpoint}': {
                    'access': 'fixture-expired', 'expires': 0,
                    'refresh': f'fixture-refresh-{fixture.refreshes}',
                    'provider_data': json.dumps({
                        'issuer': server.origin, 'client_id': 'fixture-client',
                        'token_endpoint': server.origin + '/token', 'resource': endpoint,
                    }),
                }}))
                before = fixture.refreshes
                unavailable = subprocess.run(
                    command, env=dict(env, HOME=temporary), cwd=temporary,
                    capture_output=True, text=True, timeout=20,
                )
                rotations = fixture.refreshes - before
                print(f'unavailable_keychain_exit={unavailable.returncode}; unavailable_keychain_refreshes={rotations}')
                assert unavailable.returncode == 1 and 'LoginRequired' in unavailable.stderr and rotations == 0
                fixture.reject_open = False
                fixture.ping_answered.clear()
                migration = subprocess.run(
                    command + [temporary], env=dict(env, OXAP_KEYCHAIN_SERVICE=migration_service),
                    cwd=temporary, capture_output=True, text=True, timeout=20,
                )
                rotations = fixture.refreshes - before
                print(f'file_migration_exit={migration.returncode}; file_migration_refreshes={rotations}')
                assert migration.returncode == 0 and migration.stdout.strip() == 'echoed:hello' and rotations == 1
                migrated = True
                print('PASS')
            finally:
                server.shutdown()
                thread.join()
                cleanups = []
                for entry, created in ((service, signed_in), (migration_service, migrated)):
                    cleanup = subprocess.run(
                        ['/usr/bin/security', 'delete-generic-password', '-a', 'auth.shared.json', '-s', entry],
                        env=env, cwd=temporary, capture_output=True, timeout=10,
                    )
                    cleanups.append((cleanup.returncode, created))
                codes = ','.join(str(code) for code, _ in cleanups)
                print(f'keychain_cleanup_exits={codes}')
                assert all(not created or code == 0 for code, created in cleanups), 'fixture Keychain cleanup failed'


if __name__ == '__main__':
    main()
