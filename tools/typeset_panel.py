#!/usr/bin/env python3
"""Collect independent takes before opening them. Writes only to paths chosen by the caller."""
import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import sys
import tempfile

VERSION = "typeset-review-panel/v1"
LIMIT = 2 * 1024 * 1024


def require(ok, message):
    if not ok:
        raise ValueError(message)


def unique(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, "duplicate JSON property")
        result[key] = value
    return result


def load(file):
    data = Path(file).read_bytes()
    require(len(data) <= LIMIT * 2, "input too large")
    return json.loads(data, object_pairs_hook=unique)


def canonical(data):
    return json.dumps(data, sort_keys=True, separators=(",", ":"), ensure_ascii=False,
                      allow_nan=False).encode("utf-8")


def digest(data):
    return hashlib.sha256(canonical(data)).hexdigest()


def plan(file):
    data = load(file)
    require(set(data) == {"format", "repository", "revision", "question", "reviewers"}, "invalid panel fields")
    require(data["format"] == VERSION and re.fullmatch(r"(?:[0-9a-f]{40}|[0-9a-f]{64})", data["revision"]), "invalid panel revision")
    require(all(isinstance(data[k], str) and data[k].strip() for k in ("repository","question")), "invalid panel subject")
    reviewers = data["reviewers"]
    require(isinstance(reviewers, list) and 1 <= len(reviewers) <= 100, "invalid reviewer list")
    require(all(isinstance(r, str) and re.fullmatch(r"[A-Za-z0-9_.@-]{1,128}", r) for r in reviewers), "invalid reviewer ID")
    require(len({r.casefold() for r in reviewers}) == len(reviewers), "duplicate reviewer")
    return data


def private_write(path, data):
    path = Path(path)
    fd, temp = tempfile.mkstemp(prefix=".panel-", dir=path.parent)
    try:
        with os.fdopen(fd, "wb") as stream:
            stream.write(canonical(data) + b"\n")
            stream.flush()
            os.fsync(stream.fileno())
        os.link(temp, path)
    finally:
        os.unlink(temp)


def commitment(opening):
    return {"format": "typeset-review-commitment/v1", "panel": opening["panel"],
            "reviewer": opening["reviewer"], "sha256": digest(opening)}


def freeze(panel, commitments):
    by_reviewer = {}
    for item in commitments:
        require(set(item) == {"format","panel","reviewer","sha256"}
                and item["format"] == "typeset-review-commitment/v1" and item["panel"] == digest(panel),
                "commitment belongs to another panel or format")
        require(re.fullmatch(r"[0-9a-f]{64}", item["sha256"]), "invalid commitment")
        key = item["reviewer"]
        require(key in panel["reviewers"] and key not in by_reviewer, "unexpected or repeated reviewer")
        by_reviewer[key] = item
    require(set(by_reviewer) == set(panel["reviewers"]), "still waiting for one or more commitments")
    return {"format": "typeset-review-round/v1", "panel": digest(panel),
            "commitments": [by_reviewer[r] for r in panel["reviewers"]]}


def run():
    top = argparse.ArgumentParser(description=__doc__)
    subs = top.add_subparsers(dest="cmd", required=True)
    p = subs.add_parser("seal", help="save a private opening and print the public commitment")
    p.add_argument("plan")
    p.add_argument("reviewer")
    p.add_argument("contribution", type=Path)
    p.add_argument("--private", required=True, type=Path)
    p = subs.add_parser("freeze", help="freeze one exact commitment per invited reviewer")
    p.add_argument("plan")
    p.add_argument("commitments", nargs="+")
    p = subs.add_parser("open", help="disclose this contribution against an already frozen round")
    p.add_argument("plan")
    p.add_argument("round")
    p.add_argument("opening")
    args = top.parse_args()
    panel = plan(args.plan)
    if args.cmd == "seal":
        require(args.reviewer in panel["reviewers"], "not on the panel")
        require(args.contribution.stat().st_size <= LIMIT, "review draft too large")
        body = args.contribution.read_bytes()
        require(len(body) <= LIMIT, "review draft too large")
        opening = {"panel": digest(panel), "reviewer": args.reviewer, "nonce": secrets.token_hex(32),
                   "content": base64.b64encode(body).decode("ascii")}
        private_write(args.private, opening)
        result = commitment(opening)
    elif args.cmd == "freeze":
        result = freeze(panel, [load(path) for path in args.commitments])
    else:
        round_ = load(args.round)
        require(round_ == freeze(panel, round_["commitments"]), "invalid frozen round")
        opening = load(args.opening)
        require(set(opening) == {"panel","reviewer","nonce","content"} and opening["panel"] == digest(panel), "invalid opening")
        require(re.fullmatch(r"[0-9a-f]{64}", opening["nonce"]), "invalid opening nonce")
        require(commitment(opening) in round_["commitments"], "opening differs from the frozen commitment")
        body = base64.b64decode(opening["content"], validate=True)
        require(len(body) <= LIMIT, "review draft too large")
        result = {"format":"typeset-review-contribution/v1", "round":digest(round_),
                  "repository":panel["repository"], "revision":panel["revision"],
                  "opening":opening, "text":body.decode("utf-8"), "sha256":hashlib.sha256(body).hexdigest()}
    print(json.dumps(result, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    try:
        run()
    except (OSError, TypeError, ValueError, KeyError) as exc:
        sys.exit(f"typeset panel: {exc}")
