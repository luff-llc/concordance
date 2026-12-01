#!/usr/bin/env python3
"""Report local packages and staging deployments from app checkouts, or run a disposable catalog demo."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile


def run(catalogs, evidence, as_json):
    command = [os.environ.get("CONCORDANCE_BIN", "concordance"), "rollout", *catalogs,
               "--platform", "android", "--platform", "web"]
    if evidence:
        command.extend(["--evidence", evidence])
    if as_json:
        command.append("--json")
    subprocess.run(command, check=True)


def demo(root, as_json):
    blank = root / "blank"
    ios_only = root / "ios-only"
    for directory in [blank, ios_only]:
        (directory / "catalog").mkdir(parents=True)
        (directory / "catalog.toml").write_text(
            'repo_root = "."\n[platforms]\nios = "."\nandroid = "."\nweb = "."\n'
            '[report]\nbaseline = "ios"\ntarget = "android"\n'
        )
    entry = {
        "id": "shelves.browse", "title": "Browse shelves", "summary": "Open the saved shelves.",
        "surfaces": ["home"], "interactions": [{"trigger": "Open the app", "result": "Shelves appear."}],
        "states": ["empty"], "settings": [], "data": {"reads": ["shelves"], "writes": []},
        "copy": [], "accessibility": {"label": "", "identifier": "", "notes": []},
        "design": [], "depends_on": [], "impact": "medium",
        "platforms": {"ios": {"status": "implemented", "source": ["Shelves.swift"]}},
        "acceptance": [{"given": "An empty library", "when": "The app opens", "then": "The empty shelves appear."}],
    }
    (ios_only / "catalog" / "shelves.yaml").write_text(json.dumps([entry]))
    (ios_only / "Shelves.swift").write_text("struct Shelves {}\n")
    run([blank, ios_only], None, as_json)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--apps-root", type=Path, help="directory containing the tawny and sepia checkouts")
    group.add_argument("--demo", action="store_true", help="create temporary blank and iOS-only catalogs")
    parser.add_argument("--json", action="store_true", help="emit the same report as JSON")
    parser.add_argument("--evidence", type=Path, help="use this evidence file with the app checkouts")
    args = parser.parse_args()
    if args.demo:
        if args.evidence:
            parser.error("--evidence applies to the app checkouts")
        with tempfile.TemporaryDirectory(prefix="concordance-rollout-") as scratch:
            demo(Path(scratch), args.json)
    else:
        catalogs = [args.apps_root / app / "spec" / app for app in ("tawny", "sepia")]
        evidence = args.evidence or Path(__file__).with_name("ports.toml")
        run(catalogs, evidence, args.json)


if __name__ == "__main__":
    main()
