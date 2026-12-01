#!/usr/bin/env python3
"""Read a GitHub PR and the selected participant's Galley exchange into one portable snapshot."""
import argparse
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile

from typeset_return import command, exchange
from typeset_review import repository, require


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("pull", help="GitHub pull request URL")
    parser.add_argument("--expect", required=True, help="full PR head SHA the participant was asked to read")
    parser.add_argument("--project", required=True, help="saved Galley project binding")
    parser.add_argument("--agent", help="saved Galley participant selector")
    parser.add_argument("--record-branch", help="include contributions published on this evidence branch")
    parser.add_argument("--records", type=Path, help="also include a local record directory")
    args = parser.parse_args()
    match = re.fullmatch(r"https://github\.com/([\w.-]+)/([\w.-]+)/pull/([1-9]\d*)/?", args.pull, re.ASCII)
    require(match and all(part not in {".", ".."} for part in match.groups()[:2]), "expected a GitHub pull request URL")
    require(re.fullmatch(r"[0-9a-f]{40}", args.expect), "expected a full lowercase GitHub commit SHA")
    owner, name, number = match.groups()
    slug = f"{owner}/{name}"
    source = {"repository":repository(slug), "revision":args.expect, "url":args.pull.rstrip("/")}
    with tempfile.TemporaryDirectory(prefix="typeset-desk-") as directory:
        work = Path(directory)
        saved = exchange(args.project, args.agent, "export", {"source":source}, work)
        path = work / "exchange-snapshot.json"
        path.write_text(json.dumps(saved), encoding="utf-8")
        argv = ["concordance", "project", "github", slug, number, "--revision", "head",
                "--expect", args.expect, "--exchange", str(path)]
        if args.record_branch:
            argv.extend(["--record-branch", args.record_branch])
        if args.records:
            argv.extend(["--records", str(args.records)])
        bundle = command(argv)
    json.dump(bundle, sys.stdout, ensure_ascii=False, indent=2, allow_nan=False)
    print()


if __name__ == "__main__":
    try:
        main()
    except (OSError, TypeError, KeyError, ValueError, subprocess.SubprocessError) as exc:
        sys.exit(f"typeset desk: {exc}")
