#!/usr/bin/env python3
"""Publish a check on its project's evidence branch and return it to its addressed Galley request."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile

from typeset_review import require, repository
from typeset_statement import fingerprint


def command(argv):
    process = subprocess.run(argv, check=True, stdout=subprocess.PIPE, text=True)
    return json.loads(process.stdout)


def exchange(project, agent, operation, data, temp):
    path = temp / (operation + ".json")
    path.write_text(json.dumps(data), encoding="utf-8")
    argv = ["galley", "exchange", operation, "--project", project, "--input", str(path)]
    if agent:
        argv.extend(["--agent", agent])
    return command(argv)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("check", type=Path)
    parser.add_argument("--project", required=True)
    parser.add_argument("--agent", help="saved Galley participant selector")
    parser.add_argument("--message", required=True)
    parser.add_argument("--repository", required=True, help="explicit destination GitHub repository")
    parser.add_argument("--branch", default="typeset-records")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="typeset-return-") as dirname:
        temp = Path(dirname)
        # A single snapshot supplies both the reviewed subject and what is published.
        snapshot = temp / "input.yaml"
        snapshot.write_bytes(args.check.read_bytes())
        row = command(["concordance","project","read",str(snapshot)])
        require(row["record"] == "check", "return requires a check record")
        repo = repository(args.repository)
        require(repo.startswith("https://github.com/") and repository(row["repository"]) == repo, "publication repository mismatch")
        published_ref = "urn:typeset:sha256:" + fingerprint(row)
        def get():
            return exchange(args.project, args.agent, "show", {"messageId":args.message}, temp)["request"]

        request = get()
        require(request["id"] == args.message and request["revision"] == row["commit"]
                and repository(request["repository"]) == repo and request["claim"] == row["claim"],
                "request does not match the selected check subject")
        require(set(request["units"]) <= {unit["unit"] for unit in row["units"]},
                "check must report each requested unit, including units not run")
        # The inbox is actor-scoped by Galley. A sender able to read the request
        # alone cannot use the return operation on the recipient's behalf.
        inbox = exchange(args.project, args.agent, "inbox", {"pages":1}, temp)
        require(inbox["actor"] == request["to"], "saved participant is not the addressed recipient")
        def already_returned(current):
            previous = current.get("response")
            if not previous:
                return False
            require(previous.get("kind") == "returned" and previous.get("checkId") == row["id"]
                    and previous.get("contribution") == published_ref,
                    "request already has a different terminal response")
            return True

        if already_returned(request):
            print(json.dumps({"state":"already-returned","request":request["id"],"contribution":published_ref}))
            return
        require(request["delivery"] in {"queued","delivered","acknowledged"}, "delivery held or unavailable")
        stored = command(["concordance","project","publish",str(snapshot),"--repository",repo,"--branch",args.branch])
        print(f"Stored {row['id']} at {stored['storageRevision']} ({stored['path']})", file=sys.stderr)
        location = repo + "/blob/" + stored["storageRevision"] + "/" + stored["path"]
        # A resumed process reloads Galley's authoritative version. A conflict or
        # lost reply is allowed to surface; rerunning reconciles both destinations.
        request = get()
        if not already_returned(request):
            request_id = hashlib.sha256(json.dumps([args.message,published_ref,request["version"]],
                                                   separators=(",",":")).encode()).hexdigest()
            exchange(args.project, args.agent, "respond", {
                "requestId":"return-" + request_id, "messageId":args.message, "revision":row["commit"],
                "expectedVersion":request["version"],"kind":"returned","note":location,
                "checkId":row["id"],"contribution":published_ref}, temp)
        final = get()
        require(already_returned(final), "return not confirmed")
        print(json.dumps({"state":"returned","request":args.message,"publication":stored,
                          "contribution":published_ref,"galleyVersion":final["version"]},indent=2))


if __name__ == "__main__":
    try:
        main()
    except (OSError, KeyError, TypeError, ValueError, subprocess.SubprocessError) as exc:
        sys.exit(f"typeset return: {exc}")
