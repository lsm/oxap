"""Compare malformed MCP OAuth responses at both command-line entry points."""
import http.server
from pathlib import Path
import queue
import runpy
import subprocess
import sys
import tempfile
import threading
import urllib.request

login = runpy.run_path(str(Path(__file__).with_name("rust-auth-mcp-login.py")))
BaseServer = login["Server"]
REQUESTS = login["REQUESTS"]


class Server(BaseServer):
    def reply(self, status, value, session=False):
        path, code, body = self.server.response
        if self.path != path:
            return super().reply(status, value, session)
        self.send_response(code)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def run(binary, endpoint, callback):
    BaseServer.requests.clear()
    with tempfile.TemporaryDirectory() as home, subprocess.Popen(
        [binary, "auth", "mcp-login", "--endpoint", endpoint],
        cwd=home,
        env={"HOME": home, "NODE_ENV": "test"},
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    ) as process:
        if callback:
            lines = queue.Queue()
            reader = threading.Thread(target=lambda: lines.put(process.stdout.readline()))
            reader.start()
        try:
            if callback:
                url = lines.get(timeout=15).rstrip("\n")
                assert url.startswith(endpoint.removesuffix("/mcp") + "/authorize?")
                with urllib.request.urlopen(url, timeout=10) as response:
                    assert response.status == 200
            stdout, stderr = process.communicate(timeout=15)
            assert stdout == "", stdout
            assert not (Path(home) / ".oxap" / "auth.json").exists()
            return process.returncode, stderr.strip(), BaseServer.requests.copy()
        finally:
            if process.poll() is None:
                process.kill()
                process.wait()
            if callback:
                reader.join()


def main():
    assert sys.platform == "linux"
    zig, rust = [Path(arg).resolve(strict=True) for arg in sys.argv[1:]]
    cases = [
        ("/resource-metadata", 200, b"!", "SyntaxError"),
        ("/resource-metadata", 200, b"[]", "InvalidOAuthMetadata"),
        ("/register", 201, b"{", "UnexpectedEndOfInput"),
        ("/register", 201, b'{"client_id":"synthetic","client_id":null}', "DuplicateField"),
        ("/register", 201, b"[]", "InvalidOAuthResponse"),
        ("/token", 200, b"!", "SyntaxError"),
        ("/token", 200, b"[]", "InvalidOAuthResponse"),
        ("/token", 400, b"!", "OAuthRequestFailed"),
        ("/token", 200, b'"' + b"x" * (256 * 1024) + b'"', "RequestFailed"),
    ]
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Server) as server:
        server.origin = f"http://127.0.0.1:{server.server_port}"
        endpoint = server.origin + "/mcp"
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        try:
            failures = []
            for path, status, body, code in cases:
                server.response = path, status, body
                end = next(i for i, (_, route) in enumerate(REQUESTS, 1) if route == path)
                expected = (1, "error: " + code, REQUESTS[:end])
                zig_exit, zig_stderr, zig_requests = run(zig, endpoint, path == "/token")
                zig_result = (zig_exit, zig_stderr.partition("\n")[0], zig_requests)
                rust_result = run(rust, endpoint, path == "/token")
                print(f"{path}: Zig={zig_result[:2]} Rust={rust_result[:2]} requests={end}")
                assert zig_result == expected, zig_result
                if rust_result != expected:
                    failures.append((path, code, rust_result))
            assert not failures, failures
        finally:
            server.shutdown()
            thread.join()


if __name__ == "__main__":
    main()
