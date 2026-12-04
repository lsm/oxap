import http.server
from pathlib import Path
import queue
import re
import runpy
import subprocess
import sys
import tempfile
import threading
import urllib.parse
import urllib.request

Server = runpy.run_path(str(Path(__file__).with_name("oapx-mcp-oauth-login.py")))["Server"]

REQUESTS = [
    ("POST", "/mcp"),
    ("GET", "/resource-metadata"),
    ("GET", "/.well-known/oauth-authorization-server"),
    ("POST", "/register"),
    ("GET", "/authorize"),
    ("POST", "/token"),
]


def check_zig_status(zig, endpoint, home, env):
    status = subprocess.run(
        [zig, "auth", "mcp-status", "--endpoint", endpoint],
        cwd=home,
        env=env,
        capture_output=True,
        text=True,
        timeout=15,
    )
    assert (status.returncode, status.stdout, status.stderr) == (
        0, "authenticated (refreshable)\n", ""
    )


def login(binary, zig, endpoint, check_status=check_zig_status):
    Server.requests.clear()
    with tempfile.TemporaryDirectory() as home:
        env = {"HOME": home, "NODE_ENV": "test"}
        args = ["--endpoint", endpoint]
        with subprocess.Popen(
            [binary, "auth", "mcp-login", *args],
            cwd=home,
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        ) as process:
            lines = queue.Queue()
            reader = threading.Thread(target=lambda: lines.put(process.stdout.readline()))
            reader.start()
            try:
                url = lines.get(timeout=15)
                assert url.startswith(endpoint.removesuffix("/mcp") + "/authorize?"), (
                    f"authorization URL absent, exit={process.poll()}"
                )
                assert url.endswith("\n")
                with urllib.request.urlopen(url.rstrip("\n"), timeout=10) as browser:
                    assert browser.status == 200
                stdout, stderr = process.communicate(timeout=15)
                assert (process.returncode, stdout, stderr) == (0, "authenticated\n", "")
            finally:
                if process.poll() is None:
                    process.kill()
                    process.wait()
                reader.join()
        assert Server.requests == REQUESTS, Server.requests
        assert (Path(home) / ".oxap" / "auth.json").stat().st_mode & 0o777 == 0o600
        check_status(zig, endpoint, home, env)
        return re.sub(
            r"(?<=localhost%3A)\d+|(?<=code_challenge=)[^&]+|(?<=state=)[^&]+",
            "<dynamic>",
            url,
        )


def main():
    assert sys.platform == "linux", "Use Linux to keep credentials in the throwaway file"
    zig, rust = (Path(arg).resolve(strict=True) for arg in sys.argv[1:])
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Server) as server:
        server.origin = f"http://127.0.0.1:{server.server_port}"
        endpoint = server.origin + "/mcp"
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        try:
            for scope in ("challenge", "metadata", "none"):
                Server.scope_mode = scope
                assert login(zig, zig, endpoint) == login(rust, zig, endpoint), (
                    f"authorization URL differs for scope={scope}"
                )
                print(f"scope={scope}: Zig=0 Rust=0 status=0, {len(REQUESTS)} requests per login")
        finally:
            server.shutdown()
            thread.join()


if __name__ == "__main__":
    main()
