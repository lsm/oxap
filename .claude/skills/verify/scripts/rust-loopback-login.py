import json
import os
import subprocess
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Thread


TOKEN = {"access_token": "stub-access", "refresh_token": "stub-refresh"}
REPLIES = {
    ("POST", "/v1/oauth/token"): TOKEN,
    ("POST", "/api/accounts/deviceauth/usercode"): {
        "device_auth_id": "stub-id", "user_code": "STUB", "interval": "0",
    },
    ("POST", "/api/accounts/deviceauth/token"): {
        "authorization_code": "stub-code", "code_verifier": "stub-verifier",
    },
    ("POST", "/oauth/token"): TOKEN,
    ("POST", "/login/device/code"): {
        "device_code": "stub-code", "user_code": "STUB",
        "verification_uri": "https://github.com/login/device", "expires_in": 5,
    },
    ("POST", "/login/oauth/access_token"): {"access_token": "stub-refresh"},
    ("GET", "/copilot_internal/v2/token"): {
        "token": "stub-access", "expires_at": 4102444800,
    },
}


class Stub(BaseHTTPRequestHandler):
    def reply(self):
        body = self.rfile.read(int(self.headers.get("Content-Length", 0))).decode()
        key = (self.command, self.path)
        self.server.requests.append((key, self.headers.get("Authorization"), body))
        response = json.dumps(REPLIES.get(key, {})).encode()
        self.send_response(200 if key in REPLIES else 404)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(response)))
        self.end_headers()
        self.wfile.write(response)

    do_GET = do_POST = do_CONNECT = reply

    def log_message(self, *args):
        pass


def main():
    binary = Path(sys.argv[1]).resolve()
    with ThreadingHTTPServer(("127.0.0.1", 0), Stub) as server:
        server.requests = []
        port = server.server_port
        proxy = f"http://127.0.0.1:{port}"
        worker = Thread(target=server.serve_forever)
        worker.start()
        try:
            for provider in ("anthropic", "codex", "copilot"):
                result = subprocess.run(
                    [str(binary), provider, str(port)], input="stub-code#stub-state\n",
                    text=True, capture_output=True, timeout=10, check=False,
                    env={"NODE_ENV": "test", "NO_PROXY": "127.0.0.1",
                         "HTTP_PROXY": proxy, "HTTPS_PROXY": proxy},
                )
                print(result.stdout, end="")
                print(result.stderr, end="", file=sys.stderr)
                print(f"{provider} exit={result.returncode}")
                assert result.returncode == 0 and f"signed in: {provider}\n" in result.stdout
        finally:
            server.shutdown()
            worker.join()
    assert all(key in REPLIES or key[1].startswith("/models/") for key, _, _ in server.requests)
    grants = [(key, auth, body) for key, auth, body in server.requests if key in REPLIES]
    assert [key for key, _, _ in grants] == list(REPLIES)
    assert json.loads(grants[0][2])["code"] == "stub-code"
    assert "code=stub-code" in grants[3][2]
    assert grants[-1][1] == "Bearer stub-refresh"
    for (method, path), _, _ in grants:
        print(f"{method} {path}")
    print(f"Completed 3 logins with {len(grants)} grant requests")


if __name__ == "__main__":
    main()
