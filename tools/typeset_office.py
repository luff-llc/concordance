#!/usr/bin/env python3
"""Evaluate standing project duties against an offline bundle. Emit exceptions and addressed request drafts."""
import argparse
import hashlib
import json
from datetime import datetime, timezone
from pathlib import Path
import sys

from typeset_review import SCHEMA, keyed, read, report, repository, require


def instant(text):
    value = datetime.fromisoformat(text.replace("Z", "+00:00"))
    require(value.tzinfo is not None, "timestamps need a timezone")
    return value.astimezone(timezone.utc)


def summarize(duty, bundle, evaluations, now):
    source = bundle["source"]
    claim_id = duty["claim"]
    requested = duty["units"]
    require(isinstance(requested, list) and requested and all(isinstance(unit, str) and unit for unit in requested)
            and len(requested) == len(set(requested)), "invalid duty units")
    deadline = instant(duty["due"])
    claim = next((row for row in bundle["claims"] if row["id"] == claim_id), None)
    checks = [row for row in bundle["checks"] if row["claim"] == claim_id]
    replaced = {row.get("supersedes") for row in checks}
    current = [row for row in checks if row["id"] not in replaced]
    examined = []
    for row in current:
        result = evaluations[row["id"]]
        if result["independent"]:
            examined.append({"id":row["id"], "coverage":{u:result["units"].get(u, "not-run") for u in requested}})
    passing = [item["id"] for item in examined if set(item["coverage"].values()) == {"passed"}]
    failed = [item["id"] for item in examined if "failed" in item["coverage"].values()]
    decisions = [decision for decision in bundle["decisions"]
                 if decision.get("claim") == claim_id and decision.get("checkId") in passing]
    acceptors = duty.get("acceptors", [])
    require(isinstance(acceptors, list) and all(isinstance(a,str) and a.strip() for a in acceptors),
            "acceptors must be a list of actor IDs")
    authorized = [d for d in decisions if d.get("actor") in acceptors]
    if not claim:
        state = "missing-claim"
    elif any(row.get("supersedes") == claim_id for row in bundle["claims"]):
        state = "superseded-claim"
    elif set(requested) - {unit["id"] for unit in claim["units"]}:
        state = "definition-changed"
    elif failed:
        state = "conflicting-checks" if passing else "failed-check"
    elif not passing:
        state = "incomplete-check" if examined else "awaiting-independent-check"
    elif any(d["decision"] == "rejected" for d in authorized):
        state = "decision-disputed"
    elif acceptors and not any(d["decision"] == "accepted" for d in authorized):
        state = "awaiting-acceptance"
    else:
        state = "covered-by-records"
    due = state != "covered-by-records" and now >= deadline
    subject = [source["repository"], source["revision"], duty["id"], claim_id, requested, duty["due"], duty["reviewer"]]
    key = hashlib.sha256(json.dumps(subject, separators=(",",":")).encode()).hexdigest()[:40]
    result = {"id":duty["id"], "owner":duty["owner"], "due":duty["due"], "overdue":due,
              "state":state, "claim":claim_id, "checks":examined, "decisionIds":[d["id"] for d in authorized]}
    if state in {"incomplete-check", "awaiting-independent-check", "failed-check", "conflicting-checks"}:
        result["requestDraft"] = {"requestId":"office-" + key, "recipientId":duty["reviewer"],
                                  "text":duty["question"], "source":source, "claim":claim_id, "units":requested}
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("duties", type=Path)
    parser.add_argument("bundle", type=Path)
    parser.add_argument("--at", help="observation time, ISO 8601 with timezone")
    parser.add_argument("--schema", type=Path, default=SCHEMA)
    args = parser.parse_args()
    charter, bundle = read(args.duties), read(args.bundle)
    require(charter["format"] == "typeset-office/v1", "unexpected duties format")
    require(repository(charter["repository"]) == repository(bundle["source"]["repository"]), "repository mismatch")
    require(charter["revision"] == bundle["source"]["revision"], "revision changed; reopen the duty at the new revision")
    now = instant(args.at) if args.at else datetime.now(timezone.utc)
    evaluations = report(bundle, read(args.schema))["assessments"]
    rows = []
    for duty in keyed(charter["duties"], "id").values():
        require(all(isinstance(duty[k], str) and duty[k].strip() for k in ("id","owner","reviewer","claim","question")), "incomplete duty")
        rows.append(summarize(duty, bundle, evaluations, now))
    print(json.dumps({"format":"typeset-office-report/v1", "source":bundle["source"],
                      "observedAt":now.isoformat(), "duties":rows,
                      "exceptions":[r["id"] for r in rows if r["state"] != "covered-by-records"],
                      "basis":"Imported project records. The report does not authorize an action or deliver a request."}, indent=2))


if __name__ == "__main__":
    try:
        main()
    except (TypeError, ValueError, OSError, KeyError) as exc:
        sys.exit(f"typeset office: {exc}")
