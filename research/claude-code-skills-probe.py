import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile


def run_probe(binary, workdir, disabled):
    skill = "oxap-probe-skill"
    hidden = "oxap-probe-hidden"
    command = "oxap-probe-command"
    names = (skill, hidden, command)
    description = "Visible project skill for the discovery probe"
    fixtures = {
        f"skills/{skill}/SKILL.md": f"name: {skill}\ndescription: {description}",
        f"skills/{hidden}/SKILL.md": (
            f"name: {hidden}\ndescription: Model-only project skill\nuser-invocable: false"
        ),
        f"commands/{command}.md": "description: Legacy project command",
    }
    for name, frontmatter in fixtures.items():
        file = workdir / "project" / ".claude" / name
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(f"---\n{frontmatter}\n---\nProbe fixture.\n")

    home = workdir / "home"
    home.mkdir()
    environment = {
        "HOME": str(home),
        "CLAUDE_CONFIG_DIR": str(home / ".claude"),
        "PATH": os.defpath,
        "NODE_ENV": "test",
        "DISABLE_TELEMETRY": "1",
        "DISABLE_NONESSENTIAL_MODEL_CALLS": "1",
        "ANTHROPIC_BASE_URL": "http://127.0.0.1:1",
    }
    controls = ("initialize", "get_context_usage", "skills/list")
    frames = [
        {"type": "control_request", "request_id": name, "request": {"subtype": name}}
        for name in controls
    ]
    frames.append({
        "type": "user",
        "message": {"role": "user", "content": "Say hello."},
        "parent_tool_use_id": None,
    })
    args = [
        binary, "-p", "--input-format", "stream-json", "--output-format", "stream-json",
        "--verbose", "--setting-sources", "project",
    ]
    if disabled:
        args.append("--disable-slash-commands")
    result = subprocess.run(
        args, cwd=workdir / "project", env=environment, text=True, capture_output=True,
        input="".join(json.dumps(frame) + "\n" for frame in frames), timeout=25,
    )
    events = [json.loads(line) for line in result.stdout.splitlines()]
    replies = {
        event["response"]["request_id"]: event["response"]
        for event in events if event["type"] == "control_response"
    }
    assert len(replies) == len(controls) and set(replies) == set(controls), replies.keys()
    assert replies["skills/list"]["error_code"] == "unsupported_request"
    for name in ("initialize", "get_context_usage"):
        assert replies[name]["subtype"] == "success", name

    initialized = replies["initialize"]["response"]
    assert initialized["claude_code_version"] == "2.1.330"
    init = next(event for event in events if event.get("subtype") == "init")
    commands = {entry["name"]: entry for entry in initialized["commands"]}
    context = replies["get_context_usage"]["response"].get("skills") or {}
    frontmatter = {entry["name"]: entry for entry in context.get("skillFrontmatter", [])}
    assert result.returncode == 1 and any(
        event.get("error") == "authentication_failed" for event in events
    ), result.stderr
    if disabled:
        assert not commands and not init["skills"] and not frontmatter
    else:
        assert description in commands[skill]["description"]
        assert command in commands and hidden not in commands
        assert skill in init["skills"] and hidden not in init["skills"]
        assert command not in init["skills"] and all(isinstance(x, str) for x in init["skills"])
        assert {skill, hidden, command} <= frontmatter.keys()
        for name in names:
            assert set(frontmatter[name]) == {"name", "source", "path", "tokens"}
        assert set(commands[skill]) == {"name", "description", "argumentHint"}

    print(
        f"2.1.330 {'disabled' if disabled else 'default'}: "
        f"control replies={len(replies)}, skills/list=unsupported_request, "
        f"initialize commands={len(commands)}, system/init skills={len(init['skills'])}, "
        f"context entries={len(frontmatter)}, native exit={result.returncode} (no credentials)"
    )
    print(json.dumps({
        "fixture_commands": {name: commands[name] for name in names if name in commands},
        "fixture_context_fields": {name: sorted(frontmatter[name]) for name in names
                                   if name in frontmatter},
        "fixture_init_skills": [name for name in init["skills"] if name in names],
    }, sort_keys=True))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("claude", type=Path)
    binary = parser.parse_args().claude.resolve()
    with binary.open("rb") as artifact:
        print(f"Binary SHA-256: {hashlib.file_digest(artifact, 'sha256').hexdigest()}")
    with tempfile.TemporaryDirectory(prefix="oxap-claude-skills-") as temp:
        run_probe(binary, Path(temp) / "default", disabled=False)
        run_probe(binary, Path(temp) / "disabled", disabled=True)


if __name__ == "__main__":
    main()
