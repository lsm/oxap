import http.server
import json
from pathlib import Path
import runpy
import subprocess
import sys
import threading

login_journey = runpy.run_path(str(Path(__file__).with_name("rust-auth-mcp-login.py")))
Server = login_journey["Server"]


def status(binary, home, env, *args):
    result = subprocess.run(
        [binary, "auth", "mcp-status", *args],
        cwd=home,
        env=env,
        capture_output=True,
        timeout=15,
    )
    return result.returncode, result.stdout, result.stderr


def verify(zig, rust, endpoint, home, env):
    def expect(label, url, code, stdout=b"", stderr=b""):
        for peer, binary in (("Zig", zig), ("Rust", rust)):
            assert status(binary, home, env, "--endpoint", url) == (code, stdout, stderr), (
                f"{peer} differed for {label}"
            )
        print(f"{label}: Zig={code} Rust={code}, matching stdout and stderr")

    path = Path(home) / ".oxap" / "auth.json"
    original = path.read_bytes()
    store = json.loads(original)
    key = f"mcp:{endpoint}"
    credential = store[key]
    expect("Rust login", endpoint, 0, b"authenticated (refreshable)\n")
    assert path.read_bytes() == original
    for label, changes, code, stdout, stderr in (
        ("no refresh token", {"refresh": ""}, 0, b"authenticated\n", b""),
        ("expired", {"expires": 0}, 1, b"", b"error: AuthLoginFailed\n"),
        ("empty access token", {"access": ""}, 1, b"", b"error: AuthLoginFailed\n"),
        ("wrong resource", {"provider_data": credential["provider_data"].replace(
            endpoint, endpoint + "/other"
        )}, 1, b"", b"error: InvalidOAuthResponse\n"),
        ("incomplete metadata", {"provider_data": "{"}, 1, b"", b"error: UnexpectedEndOfInput\n"),
        ("array metadata", {"provider_data": json.dumps(["client", "issuer", "token", endpoint])},
         1, b"", b"error: InvalidOAuthResponse\n"),
    ):
        store[key] = credential | changes
        path.write_text(json.dumps(store))
        before = path.read_bytes()
        expect(label, endpoint, code, stdout, stderr)
        assert path.read_bytes() == before

    expect("missing", endpoint + "/another", 1, stderr=b"error: AuthLoginFailed\n")
    expect("userinfo", "https://user:synthetic-secret@example.invalid/mcp", 1,
           stderr=b"error: InvalidOAuthUrl\n")
    for peer, binary in (("Zig", zig), ("Rust", rust)):
        code, stdout, stderr = status(binary, home, env)
        assert (code, stdout, stderr.splitlines()[-1]) == (1, b"", b"error: InvalidArgument")
        assert b"auth mcp-status --endpoint <url>" in stderr, peer
    print("usage: Zig=1 Rust=1, matching diagnostic and command synopsis")


def main():
    assert sys.platform == "linux", "Use Linux to keep credentials in the throwaway file"
    zig, rust = (Path(arg).resolve(strict=True) for arg in sys.argv[1:])
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Server) as server:
        server.origin = f"http://127.0.0.1:{server.server_port}"
        Server.scope_mode = "challenge"
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        try:
            login_journey["login"](
                rust, zig, server.origin + "/mcp",
                check_status=lambda zig, endpoint, home, env: verify(zig, rust, endpoint, home, env),
            )
            assert Server.requests == login_journey["REQUESTS"], "Status made an MCP request"
        finally:
            server.shutdown()
            thread.join()


if __name__ == "__main__":
    main()
