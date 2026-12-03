#!/usr/bin/env python3
import json
import subprocess
import sys
import tempfile
import threading
import uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path


class Listing(BaseHTTPRequestHandler):
    def do_GET(self):
        body = json.dumps({"data": [{"id": "fixture-preview"}, {"id": "fixture-unknown"}]}).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


def request(kind, ident, payload):
    return json.dumps({"protocol": "oxap", "version": "0.2", "profile": "oxap.model-provider-core",
                       "type": kind, "id": ident, "payload": payload}) + "\n"


def probe(binary, home, base_url):
    cache = home / ".oxap" / "model_catalog"
    cache.mkdir(parents=True)
    (cache.parent / "auth.json").write_text(json.dumps({"deepseek": {"api_key": "fixture"}}))
    (cache / "models-dev.json").write_text(json.dumps({"deepseek": {"models": {
        "fixture-preview": {"status": "deprecated", "family": "fixture-family",
                            "release_date": "2024-04-01", "cost": {"input": 0, "output": -1,
                                                                    "cache_read": 0.25}},
        "fixture-unknown": {"status": "beta", "family": "", "cost": {"output": -1}},
        "unlisted": {"status": "deprecated"},
    }}}))
    env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "NODE_ENV": "test",
           "OXAP_KEYCHAIN_SERVICE": f"oap-model-metadata-{uuid.uuid4()}",
           "DEEPSEEK_BASE_URL": base_url}
    requests = request("provider.describe.request", "describe", {}) + request(
        "provider.models.list.request", "models", {"provider_id": "deepseek"})
    result = subprocess.run([binary, "serve", "provider", "--stdio"], input=requests,
                            text=True, capture_output=True, env=env, cwd=home, timeout=15)
    replies = [json.loads(line) for line in result.stdout.splitlines()]
    describe, listing = (replies + [{}, {}])[:2]
    models = {model["model_id"]: model for model in listing.get("payload", {}).get("models", [])}
    checks = {
        "responses": result.returncode == 0 and len(replies) == 2,
        "revision": bool(describe.get("capability_revision"))
        and describe["capability_revision"] == listing.get("capability_revision"),
        "listing": set(models) == {"fixture-preview", "fixture-unknown"},
        "published": all(models.get("fixture-preview", {}).get(key) == value for key, value in {
            "lifecycle": "deprecated", "family": "fixture-family", "release_date": "2024-04-01",
            "cost": {"input": 0, "cache_read": 0.25},
        }.items()),
        "omitted": not {"lifecycle", "family", "release_date", "cost"} & models.get("fixture-unknown", {}).keys(),
    }
    print(f"hub_exit={result.returncode} replies={len(replies)} models={len(models)} {checks}")
    print(f"passed={sum(checks.values())}/{len(checks)}")
    return 0 if all(checks.values()) else 1


def proxy_probes(binary, home, base_url):
    state = home / ".oxap"
    providers = ("openai", "deepseek")
    (state / "auth.json").write_text(json.dumps({name: {"api_key": "fixture"} for name in providers}))
    env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "NODE_ENV": "test",
           "OXAP_KEYCHAIN_SERVICE": f"oap-proxy-compatibility-{uuid.uuid4()}",
           **{f"{name.upper()}_BASE_URL": base_url for name in providers}}
    deepseek = {"max_tokens_field": "max_tokens", "supports_strict_mode": False}
    cases = (
        ("ordinary override", {}, {}),
        ("provider assertion", {"DEEPSEEK_BASE_URL_IS_PROXY": "TrUe"}, {"deepseek": deepseek}),
        ("global override", {"OXAP_BASE_URL": base_url, "DEEPSEEK_BASE_URL_IS_PROXY": "1"}, {}),
        ("global assertion", {"OXAP_BASE_URL": base_url, "OXAP_BASE_URL_IS_PROXY": "1"}, {
            "deepseek": deepseek,
            "openai": {"max_tokens_field": "max_completion_tokens", "supports_store": True,
                       "supports_developer_role": True, "supports_reasoning_effort": True},
        }),
    )
    passed = 0
    for name, flags, expected in cases:
        result = subprocess.run(
            [binary, "serve", "provider", "--stdio"], env={**env, **flags}, cwd=home,
            input=request("provider.describe.request", "describe", {}),
            text=True, capture_output=True, timeout=15,
        )
        replies = [json.loads(line) for line in result.stdout.splitlines()]
        descriptors = replies[0].get("payload", {}).get("providers", []) if replies else []
        published = {descriptor["id"]: descriptor["compatibility"]
                     for descriptor in descriptors if "compatibility" in descriptor}
        matched = (result.returncode == 0 and len(replies) == 1
                   and {descriptor["id"] for descriptor in descriptors} == set(providers)
                   and published == expected)
        print(f"{name}: hub_exit={result.returncode} descriptors={len(descriptors)} matched={matched}")
        passed += matched
    print(f"proxy_cases={passed}/{len(cases)}")
    return 0 if passed == len(cases) else 1


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="oap-model-metadata-") as directory:
        with ThreadingHTTPServer(("127.0.0.1", 0), Listing) as server:
            thread = threading.Thread(target=server.serve_forever)
            thread.start()
            try:
                binary = str(Path(sys.argv[1]).resolve())
                home = Path(directory)
                base_url = f"http://127.0.0.1:{server.server_port}"
                outcome = probe(binary, home, base_url) | proxy_probes(binary, home, base_url)
            finally:
                server.shutdown()
                thread.join()
    sys.exit(outcome)
