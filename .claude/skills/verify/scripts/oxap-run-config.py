#!/usr/bin/env python3
"""Runs `oxap run` end to end and shows it reaches its endpoint through
`serve --config`: a backend, a registry entry, a model refusal and the
remote-provider settings all behave as before, and no server file is left.
Usage: oxap-run-config.py <oxap binary>."""
import json
import os
import pathlib
import signal
import socket
import subprocess
import sys
import tempfile
import time
import uuid


def main():
    binary = str(pathlib.Path(sys.argv[1]).resolve())
    with tempfile.TemporaryDirectory(prefix="oxap-run-config-") as scratch:
        root = pathlib.Path(scratch)
        home, tmp = root / "home", root / "tmp"
        home.mkdir()
        tmp.mkdir()
        env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "TMPDIR": str(tmp),
               "OXAP_KEYCHAIN_SERVICE": "oxap-run-config-" + uuid.uuid4().hex}

        def run(name, args, extra=None):
            result = subprocess.run([binary, "run", *args], cwd=root, env=dict(env, **(extra or {})),
                                    capture_output=True, text=True, timeout=60)
            left = sorted(p.name for p in tmp.iterdir())
            print(f"{name}: exit={result.returncode} stdout={result.stdout.strip()!r} "
                  f"stderr={result.stderr.strip()[-160:]!r} left={left}")
            assert left == [], f"{name}: server file left behind"
            return result

        memory = run("memory backend", ["--approve", "--backend", "memory", "hello"])
        assert memory.stdout.strip() == "I will use the scripted tool.", "memory backend did not stream its text"
        assert memory.returncode == 1 and "asked a question" in memory.stderr, "memory backend did not reach its question"

        (root / "registry.json").write_text(json.dumps({"adapters": {"other": {"type": "copilot"}, "work": {"type": "memory"}}}))
        entry = run("registry entry", ["--approve", "--backend", "work", "--config", "registry.json", "hello"])
        assert (entry.returncode, entry.stdout, entry.stderr) == (memory.returncode, memory.stdout, memory.stderr), \
            "registry entry answered differently"

        missing = run("missing entry", ["--backend", "absent", "--config", "registry.json", "hello"])
        assert missing.returncode == 1 and 'no adapter named "absent"' in missing.stderr

        (root / "broken.json").write_text("[1]")
        broken = run("broken registry", ["--backend", "work", "--config", "broken.json", "hello"])
        assert broken.returncode == 1 and "is not a registry" in broken.stderr

        (root / "typo.json").write_text(json.dumps({"adapters": {"work": {"type": "memory"}}, "tool_source": {}}))
        typo = run("registry member typo", ["--backend", "work", "--config", "typo.json", "hello"])
        assert typo.returncode == 1 and "is not a registry" in typo.stderr

        model = run("malformed model", ["--model", "not-a-ref", "hello"])
        assert model.returncode == 1 and "model takes a model ref" in model.stderr

        env_model = run("malformed OXAP_OAP_MODEL", ["hello"], {"OXAP_OAP_MODEL": "not-a-ref"})
        assert env_model.returncode == 1 and "model takes a model ref" in env_model.stderr

        remote = run("remote provider security", ["hello"],
                     {"OXAP_PROVIDER_SERVICE_URL": "http://127.0.0.1:9", "OXAP_PROVIDER_SERVICE_SECURITY": "bogus"})
        assert remote.returncode == 1 and "InvalidProviderServiceSecurity" in remote.stderr

        harness = run("remote provider ignored by a harness", ["--approve", "--backend", "memory", "hello"],
                      {"OXAP_PROVIDER_SERVICE_URL": "http://127.0.0.1:9", "OXAP_PROVIDER_SERVICE_SECURITY": "bogus"})
        assert (harness.returncode, harness.stdout, harness.stderr) == (memory.returncode, memory.stdout, memory.stderr), \
            "a harness backend read the remote-provider settings"

        stuck = root / "stuck-harness"
        stuck.write_text("#!/bin/sh\nexec sleep 60\n")
        stuck.chmod(0o755)
        (root / "stuck.json").write_text(json.dumps({"adapters": {"stuck": {
            "type": "pi", "executable": str(stuck), "environment": ["SECRET_PROBE=s3cret"]}}}))
        child = subprocess.Popen([binary, "run", "--backend", "stuck", "--config", "stuck.json", "hello"], cwd=root,
                                 env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
                                 start_new_session=True)
        time.sleep(1)
        deadline = time.monotonic() + 15
        while any(tmp.iterdir()) and time.monotonic() < deadline:
            time.sleep(0.1)
        during = sorted(p.name for p in tmp.iterdir())
        running = child.poll() is None
        os.killpg(child.pid, signal.SIGINT)
        try:
            child.communicate(timeout=30)
        except subprocess.TimeoutExpired:
            os.killpg(child.pid, signal.SIGKILL)
            child.communicate()
        after = sorted(p.name for p in tmp.iterdir())
        print(f"interrupted run: running={running} during={during} after={after}")
        assert running, "the stuck run ended on its own, so the interrupt proves nothing"
        assert during == [] and after == [], "the server file outlived the endpoint's startup"

        silent = socket.socket()
        silent.bind(("127.0.0.1", 0))
        silent.listen(8)
        starting = subprocess.Popen([binary, "run", "hello"], cwd=root, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                    text=True, start_new_session=True,
                                    env=dict(env, OXAP_PROVIDER_SERVICE_URL=f"http://127.0.0.1:{silent.getsockname()[1]}",
                                             OXAP_PROVIDER_SERVICE_SECURITY="loopback"))
        deadline = time.monotonic() + 10
        while not any(tmp.iterdir()) and time.monotonic() < deadline:
            time.sleep(0.05)
        time.sleep(0.5)
        held = sorted(p.name for p in tmp.iterdir())
        still = starting.poll() is None
        os.killpg(starting.pid, signal.SIGINT)
        try:
            starting.communicate(timeout=30)
        except subprocess.TimeoutExpired:
            os.killpg(starting.pid, signal.SIGKILL)
            starting.communicate()
        silent.close()
        after = sorted(p.name for p in tmp.iterdir())
        print(f"interrupted startup: running={still} held={held} exit={starting.returncode} after={after}")
        assert still and held, "the endpoint was not held in startup, so the interrupt proves nothing"
        assert after == [], "the server file outlived an interrupted startup"
        assert starting.returncode == -signal.SIGINT, "the interrupt did not end oxap run by SIGINT"

        (root / "server.json").write_text(json.dumps(
            {"agent": {"stdio": "raw", "adapter": "oxap", "adapters": {"oxap": {"type": "oapx"}}}}))
        token = subprocess.run([binary, "serve", "--config", "server.json"], cwd=root, input="",
                               env=dict(env, OXAP_PROVIDER_SERVICE_TOKEN="abc"),
                               capture_output=True, text=True, timeout=60)
        print(f"serve --config token without URL: exit={token.returncode} stderr={token.stderr.strip()[-160:]!r}")
        assert token.returncode == 1 and "ProviderServiceUrlRequired" in token.stderr
    print("ok")


if __name__ == "__main__":
    main()
