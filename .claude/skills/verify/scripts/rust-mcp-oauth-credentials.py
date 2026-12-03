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
    service = f'oap-verify-{uuid.uuid4()}'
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
        with http.server.ThreadingHTTPServer(('127.0.0.1', 0), fixture) as server:
            server.origin = f'http://127.0.0.1:{server.server_port}'
            command = ['/usr/bin/sandbox-exec', '-f', str(profile), binary, server.origin + '/mcp']
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            signed_in = False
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
                    assert fixture.refreshes == 2, 'expected one expiry refresh and one rejection refresh total'
                    assert fixture.requests.count(('DELETE', '/mcp')) == attempt
                    assert fixture.ping_answered.is_set()
                print(f'PASS: login_exit={status}; bridge_exits=0,0; result=echoed:hello; refreshes={fixture.refreshes}; closes=2')
            finally:
                server.shutdown()
                thread.join()
                cleanup = subprocess.run(
                    ['/usr/bin/security', 'delete-generic-password', '-a', 'auth.shared.json', '-s', service],
                    env=env, cwd=temporary, capture_output=True, timeout=10,
                )
                print(f'keychain_cleanup_exit={cleanup.returncode}')
                assert not signed_in or cleanup.returncode == 0, 'failed to delete the fixture keychain item'


if __name__ == '__main__':
    main()
