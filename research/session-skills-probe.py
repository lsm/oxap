"""Observe the pinned Claude Code and Pi skill controls without credentials."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory


def write_skill(path, name):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(f"---\nname: {name}\ndescription: Probe {name}\n---\nReply with hello.\n")


def run(binary, flags, directory, environment, frames=()):
    return subprocess.run(
        [binary, *flags], cwd=directory, env=environment,
        input="".join(json.dumps(frame) + "\n" for frame in frames),
        capture_output=True, text=True, timeout=25,
    )


def probe_claude(binary, root, environment):
    with binary.open("rb") as artifact:
        print(f"Claude Code SHA-256: {hashlib.file_digest(artifact, 'sha256').hexdigest()}")
    project, plugin = root / "project", root / "plugin"
    project_names = {"probe-first", "probe-second"}
    plugin_names = {"probe-plugin:plugin-first", "probe-plugin:plugin-second"}
    for name in sorted(project_names):
        write_skill(project / ".claude" / "skills" / name / "SKILL.md", name)
    for name in ("plugin-first", "plugin-second"):
        write_skill(plugin / "skills" / name / "SKILL.md", name)
    manifest = plugin / ".claude-plugin" / "plugin.json"
    manifest.parent.mkdir()
    manifest.write_text(json.dumps({"name": "probe-plugin", "version": "1.0.0"}))
    environment.update(
        CLAUDE_CONFIG_DIR=str(root / "home" / ".claude"), DISABLE_TELEMETRY="1",
        DISABLE_NONESSENTIAL_MODEL_CALLS="1", ANTHROPIC_BASE_URL="http://127.0.0.1:1",
    )
    flags = ["-p", "--input-format", "stream-json", "--output-format", "stream-json",
             "--verbose", "--plugin-dir", str(plugin)]
    overrides = json.dumps({"skillOverrides": {
        "probe-first": "off", "probe-plugin:plugin-first": "off", "plugin-first": "off",
    }})
    deny = "Skill(probe-plugin:plugin-first)"
    all_skills = project_names | plugin_names
    filtered = all_skills - {"probe-first"}
    cases = (
        ("baseline", "project", [], "Say hello.", all_skills, 1),
        ("override", "project", ["--settings", overrides], "Say hello.", filtered, 1),
        ("project slash", "project", ["--settings", overrides], "/probe-first", filtered, 0),
        ("plugin slash", "", ["--settings", overrides, "--disallowedTools", deny],
         "/probe-plugin:plugin-first", plugin_names, 1),
    )
    controls = ("initialize", "get_context_usage")
    for label, sources, extra_flags, prompt, expected, expected_exit in cases:
        frames = [{"type": "control_request", "request_id": name, "request": {"subtype": name}}
                  for name in controls]
        frames.append({"type": "user", "message": {"role": "user", "content": prompt},
                       "parent_tool_use_id": None})
        result = run(binary, [*flags, f"--setting-sources={sources}", *extra_flags],
                     project, environment, frames)
        events = [json.loads(line) for line in result.stdout.splitlines()]
        replies = [event["response"] for event in events if event["type"] == "control_response"]
        assert len(replies) == len(controls) and all(r["subtype"] == "success" for r in replies), label
        by_id = {r["request_id"]: r["response"] for r in replies}
        initialized = by_id["initialize"]
        assert initialized["claude_code_version"] == "2.1.330", label
        context = by_id["get_context_usage"]["skills"]["skillFrontmatter"]
        init = next(event for event in events if event.get("subtype") == "init")
        assert {entry["name"] for entry in initialized["commands"]} & all_skills == expected, label
        assert {entry["name"] for entry in context} & all_skills == expected, label
        assert set(init["skills"]) & all_skills == expected, label
        assert result.returncode == expected_exit, (label, result.returncode, result.stderr)
        if expected_exit == 0:
            reply = next(event["result"] for event in events if event["type"] == "result")
            assert 'Skill "probe-first" is disabled via skillOverrides' in reply, reply
            outcome = "slash command blocked by skillOverrides"
        else:
            assert any(event.get("error") == "authentication_failed" for event in events), label
            outcome = "reached authentication"
        print(f"Claude Code 2.1.330 {label}: {len(replies)} replies, {len(expected)} fixture skills "
              f"{sorted(expected)}, native exit {result.returncode} ({outcome})", flush=True)


def probe_pi(binary, root, environment):
    agent = root / "agent"
    first = agent / "skills" / "first-directory" / "SKILL.md"
    second = agent / "skills" / "probe-second" / "SKILL.md"
    write_skill(first, "probe-first")
    write_skill(second, "probe-second")
    environment["PI_CODING_AGENT_DIR"] = str(agent)
    version = run(binary, ["--version"], root, environment)
    assert version.returncode == 0 and version.stdout.strip() == "1.6.0", version.stdout
    both = {"probe-first", "probe-second"}
    other = {"probe-second"}
    cases = (
        ("baseline", [], [], both),
        ("global off", ["--no-skills"], [], set()),
        ("path opt-in", ["--no-skills", "--skill", str(second)], [], other),
        ("name opt-in", ["--no-skills", "--skill", "probe-second"], [], set()),
        ("name in settings", [], ["-probe-first"], both),
        ("path in settings", [], [f"-{first}"], other),
    )
    for label, flags, settings, expected in cases:
        (agent / "settings.json").write_text(json.dumps({"skills": settings}))
        result = run(binary, ["--mode", "rpc", "--no-session", "--no-extensions", *flags],
                     root, environment, [{"id": "probe", "type": "get_commands"}])
        assert result.returncode == 0, (label, result.returncode, result.stderr)
        reply, = (json.loads(line) for line in result.stdout.splitlines())
        assert reply["id"] == "probe" and reply["command"] == "get_commands" and reply["success"], label
        names = {entry["name"] for entry in reply["data"]["commands"] if entry["source"] == "skill"}
        assert names == {f"skill:{name}" for name in expected}, (label, names)
        print(f"Pi 1.6.0 {label}: 1 reply, {len(names)} skill commands "
              f"{sorted(names)}, native exit {result.returncode}", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("harness", choices=("claude", "pi"))
    parser.add_argument("binary", type=lambda path: Path(path).resolve())
    args = parser.parse_args()
    with TemporaryDirectory(prefix=f"oxap-{args.harness}-session-skills-") as directory:
        root = Path(directory)
        home = root / "home"
        home.mkdir()
        environment = {"HOME": str(home), "TMPDIR": directory, "PATH": os.defpath, "NODE_ENV": "test"}
        probe = probe_claude if args.harness == "claude" else probe_pi
        probe(args.binary, root, environment)


if __name__ == "__main__":
    main()
