#!/usr/bin/env python3
"""Export an unsigned in-toto Statement for one observed Typeset check."""
import argparse
import hashlib
import json
from pathlib import Path
import sys

from typeset_review import SCHEMA, read, report, require


def fingerprint(obj):
    data = json.dumps(obj, sort_keys=True, ensure_ascii=False, separators=(",", ":"), allow_nan=False)
    return hashlib.sha256(data.encode("utf-8")).hexdigest()


def run():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path)
    parser.add_argument("check")
    parser.add_argument("--schema", default=SCHEMA, type=Path)
    parser.add_argument("--artifact", type=Path, action="append", default=[],
                        help="add an artifact only when its actual SHA-256 is cited by the check")
    parser.add_argument("--disclose-source", action="store_true", help="include repository, revision and record IDs")
    args = parser.parse_args()
    bundle = read(args.bundle)
    result = report(bundle, read(args.schema))
    assessment = result["assessments"][args.check]
    check = next(c for c in bundle["checks"] if c["id"] == args.check)
    claim = next(c for c in bundle["claims"] if c["id"] == check["claim"])
    refs = []
    for unit in check["units"]:
        refs.extend(unit.get("evidence", []))
        for step in unit.get("steps", []):
            refs.extend(step.get("evidence", []))
    subjects = [{"name": "project-check.json", "digest": {"sha256": fingerprint(check)}}]
    seen = set()
    for path in args.artifact:
        digest = hashlib.sha256()
        with path.open("rb") as stream:
            for chunk in iter(lambda: stream.read(1024 * 1024), b""):
                digest.update(chunk)
        value = digest.hexdigest()
        require(any(ref.get("sha256") == value for ref in refs), "artifact digest is absent from this check")
        if value not in seen:
            subjects.append({"digest": {"sha256": value}})
            seen.add(value)
    predicate = {"claimDigest": {"sha256": fingerprint(claim)}, "outcome": assessment["outcome"],
                 "unitCounts": {s: list(assessment["units"].values()).count(s)
                                for s in ("passed","failed","partial","not-run")},
                 "attributionBasis": "declared record author IDs",
                 "differentDeclaredAuthors": assessment["independent"]}
    if args.disclose_source:
        predicate.update(repository=check["repository"], revision=check["commit"],
                         claim=claim["id"], check=check["id"])
    print(json.dumps({"_type": "https://in-toto.io/Statement/v1", "subject": subjects,
                      "predicateType": "urn:typeset:project-check:v1", "predicate": predicate}, indent=2))


if __name__ == "__main__":
    try:
        run()
    except (ValueError, KeyError, OSError, TypeError) as error:
        sys.exit(f"typeset statement: {error}")
