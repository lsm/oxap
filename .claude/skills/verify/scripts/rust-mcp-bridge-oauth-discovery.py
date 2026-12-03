"""Exercise the Rust MCP bridge against the Zig journey's OAuth fixture."""
import http.server
import importlib.util
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import uuid

fixture_path = Path(__file__).with_name("oapx-mcp-oauth-discovery.py")
spec = importlib.util.spec_from_file_location("zig_oauth_fixture", fixture_path)
fixture = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fixture)


class OAuth(fixture.OAuth):
    def do_GET(self):
        if self.server.wrong_resource and self.path == "/resource-metadata":
            self.requests.append(("GET", self.path))
            self.reply({
                "resource": self.server.origin + "/other",
                "authorization_servers": [self.server.origin],
            })
            return
        super().do_GET()


def verify(binary, wrong_resource):
    OAuth.requests = []
    with (
        tempfile.TemporaryDirectory(prefix="rust-mcp-oauth-") as home,
        http.server.ThreadingHTTPServer(("127.0.0.1", 0), OAuth) as server,
    ):
        server.origin = f"http://127.0.0.1:{server.server_port}"
        server.wrong_resource = wrong_resource
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        try:
            result = subprocess.run(
                [binary, server.origin + "/mcp", home],
                capture_output=True,
                text=True,
                timeout=20,
                env={
                    "HOME": home,
                    "TMPDIR": home,
                    "NODE_ENV": "test",
                    "OXAP_KEYCHAIN_SERVICE": f"oap-verify-{uuid.uuid4()}",
                },
            )
        finally:
            server.shutdown()
            thread.join()

        label = "wrong-resource" if wrong_resource else "valid-metadata"
        print(f"{label}: bridge_exit={result.returncode} requests={OAuth.requests}", flush=True)
        expected = [("POST", "/mcp"), ("GET", "/resource-metadata")]
        if not wrong_resource:
            expected.append(("GET", "/.well-known/oauth-authorization-server"))
        diagnostic = "OAuth(Discovery(Resource))" if wrong_resource else "HttpFailure"
        assert OAuth.requests == expected, OAuth.requests
        assert result.returncode == 1 and result.stdout == "", result
        assert result.stderr.strip() == "Error: " + diagnostic, result.stderr


if __name__ == "__main__":
    if sys.platform != "linux":
        raise SystemExit("Run this journey on Linux with a throwaway state home")
    for wrong_resource in (False, True):
        verify(sys.argv[1], wrong_resource)
    print("PASS")
