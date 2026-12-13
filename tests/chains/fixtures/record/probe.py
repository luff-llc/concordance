#!/usr/bin/env python3
"""Synthetic inputs and an independent digest check in the outer chain's Git fixture."""
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys


fixture = Path(__file__).resolve().parent
repo = fixture.parent
if not (repo / ".git").is_dir():
    sys.exit("the record probe requires the outer chain's temporary Git fixture")

ignored_tool = fixture / "ignored-probe"
ignored_data = fixture / "ignored.txt"
untracked_data = fixture / "untracked.txt"
mode = sys.argv[1]

if mode == "prepare":
    subprocess.run(
        ["git", "-C", repo, "remote", "add", "origin",
         "https://synthetic-user:synthetic-password@example.invalid/studio/fixture.git?synthetic-query"],
        check=True,
    )
    with (repo / ".git/info/exclude").open("a") as excludes:
        excludes.write("\n/record/ignored-probe\n/record/ignored.txt\n")
    shutil.copy2(__file__, ignored_tool)
    ignored_data.write_text("ignored fixture input\n")
    untracked_data.write_text("untracked fixture input\n")
elif mode == "synthetic-private-argument":
    sys.exit(3)
elif mode == "inspect":
    check = (repo / "sample.yaml").read_text()
    report = (repo / "sample.json").read_text()
    git_exe = Path(shutil.which("git"))
    expected = {
        "git": git_exe,
        "cli": ignored_tool,
        "mcp": repo / "runner/crash/server.py",
        "fixture/record/probe.py": fixture / "probe.py",
        "fixture/record/ignored.txt": ignored_data,
        "fixture/record/untracked.txt": untracked_data,
    }
    lines = {line.strip() for line in check.splitlines()}
    # Check every digest under these roles, including arguments and interpreters.
    tool_inputs = {}
    for name in ("cli-only", "mcp-only", "run-only"):
        record = (repo / f"{name}.yaml").read_text()
        roles = re.findall(r"^    (cli|mcp|run)(?:\.[\w.]+)?: ", record, re.MULTILINE)
        tool_inputs[name] = sorted(set(roles))
    print(json.dumps({
        "digests_match": all(f"{name}: {hashlib.sha256(path.read_bytes()).hexdigest()}" in lines
                             for name, path in expected.items()),
        "git_path_matches": f"git-path: {git_exe}" in lines,
        "remote_is_public": "repository: https://example.invalid/studio/fixture.git" in lines
                            and "synthetic-password" not in check and "synthetic-query" not in check,
        "arguments_are_private": "synthetic-private-argument" not in check + report,
        "tool_inputs": tool_inputs,
    }))
elif mode == "edit":
    ignored_data.write_text("changed by the recorded step\n")
else:
    sys.exit("unknown record fixture mode")
