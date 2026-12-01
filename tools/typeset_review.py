#!/usr/bin/env python3
"""Offline second reader for a Typeset JSON bundle. Uses the project's published record schema."""
import argparse
import json
import re
import sys
from collections import Counter
from datetime import date
from pathlib import Path
from urllib.parse import urlsplit

SCHEMA = Path(__file__).resolve().parent.parent / "schema" / "project-record.schema.json"


def require(condition, message):
    if not condition:
        raise ValueError(message)


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, f"duplicate JSON key: {key}")
        result[key] = value
    return result


def read(path):
    return json.loads(Path(path).read_text(encoding="utf-8"), object_pairs_hook=unique_object,
                      parse_constant=lambda value: refuse(f"invalid JSON number {value}"))


def refuse(message):
    raise ValueError(message)


def validate(value, rule, defs, path):
    """Interpret the vocabulary used in project-record.schema.json."""
    if "$ref" in rule:
        return validate(value, defs[rule["$ref"].split("/")[-1]], defs, path)
    types = {"object": dict, "array": list, "string": str, "integer": int, "boolean": bool}
    require(type(value) is types[rule["type"]], f"{path}: expected {rule['type']}")
    if "enum" in rule:
        require(value in rule["enum"], f"{path}: unknown value {value}")
    if isinstance(value, dict):
        missing = set(rule.get("required", [])) - value.keys()
        require(not missing, f"{path}: missing {sorted(missing)}")
        for key, child in value.items():
            prop = rule.get("properties", {}).get(key, rule.get("additionalProperties", True))
            require(prop is not False, f"{path}: unknown field {key}")
            if isinstance(prop, dict):
                validate(child, prop, defs, f"{path}.{key}")
    elif isinstance(value, list):
        require(len(value) >= rule.get("minItems", 0), f"{path}: too few items")
        if rule.get("uniqueItems"):
            require(len(set(map(json.dumps, value))) == len(value), f"{path}: duplicate item")
        for i, child in enumerate(value):
            validate(child, rule["items"], defs, f"{path}[{i}]")
    elif isinstance(value, str):
        require(len(value) >= rule.get("minLength", 0), f"{path}: too short")
        if "pattern" in rule:
            require(re.search(rule["pattern"], value), f"{path}: invalid text")
    elif type(value) is int:
        require(rule.get("minimum", value) <= value <= rule.get("maximum", value), f"{path}: integer out of range")


def keyed(rows, field):
    result = {}
    for row in rows:
        key = row[field]
        require(key not in result, f"duplicate {field}: {key}")
        result[key] = row
    return result


def identity(value):
    return value.strip().lower().upper().lower()


def repository(value):
    value = value.rstrip("/")
    prefix = "https://github.com/"
    if value.startswith(prefix):
        return prefix + value[len(prefix):].lower()
    if re.fullmatch(r"[\w.-]+/[\w.-]+", value, re.ASCII):
        return prefix + value.lower()
    return value


def evidence(row):
    kind = row["kind"]
    for key in ("entry", "platform", "event"):
        wanted = (kind == "catalog-verification" and key in ("entry", "platform")) or (kind == "tracker-fact" and key == "event")
        require((key in row) == wanted, f"{kind}: invalid or missing {key}")
    if kind == "url":
        ref = row["ref"]
        parsed = urlsplit(ref)
        require(parsed.scheme and not any(c.isspace() for c in ref), f"invalid evidence URL {ref}")
        if parsed.scheme in ("http", "https"):
            require(parsed.hostname and parsed.port != -1, f"invalid evidence host {ref}")


def environment(row):
    require(all(k.strip() for k in row.get("tools", {})), "blank tool name")


def outcome(values):
    statuses = set(values)
    if "failed" in statuses:
        return "failed"
    if statuses == {"passed"}:
        return "passed"
    if not statuses or statuses == {"not-run"}:
        return "not-run"
    return "partial"


def assess(claim, check):
    require(claim["commit"] == check["commit"] and claim["repository"] == check["repository"], "claim/check subject mismatch")
    units = keyed(claim["units"], "id")
    results = {key: "not-run" for key in units}
    for key, unit in keyed(check["units"], "unit").items():
        require(key in units, f"undeclared unit {key}")
        steps = unit.get("steps", [])
        statuses = []
        methods = set()
        refs = list(unit.get("evidence", []))
        environment(unit.get("environment", {}))
        for step in steps:
            environment(step.get("environment", {}))
            method, status = step["method"], step["outcome"]
            statuses.append(status)
            refs.extend(step.get("evidence", []))
            if status == "passed":
                methods.add(method)
            args = step.get("argv")
            require(method != "command" or args, "command needs argv")
            if args is not None:
                require(args and args[0].strip(), "blank program")
            require(("reason" in step) == (status == "not-run"), "step reason and outcome disagree")
            require(("exit_code" in step) == (args is not None and status != "not-run"), "invalid observed exit")
            require("expected_exit_code" not in step or args is not None, "expected exit needs argv")
            if "exit_code" in step:
                require((step["exit_code"] == step.get("expected_exit_code", 0)) == (status == "passed"), "exit and outcome disagree")
            for name in ("capture", "journey"):
                require((method == name) == (name in step), f"invalid {name} reference")
            if method == "journey":
                path, separator, anchor = step["journey"].partition("#")
                require(path.strip() and (not separator or anchor.strip()), "invalid journey")
            if method == "inspection" and status != "not-run":
                require(step.get("evidence"), "inspection step needs evidence")
        state = outcome(statuses)
        require(state == unit["outcome"], f"{key}: stored outcome differs")
        require(state == "not-run" or refs, f"{key}: missing evidence")
        require(steps or unit.get("reason"), f"{key}: omitted reason")
        require("reason" not in unit or state == "not-run", f"{key}: unexpected reason")
        for ref in refs:
            evidence(ref)
        if state == "passed":
            require(set(units[key].get("requires", [])) <= methods, f"{key}: required method missing")
        results[key] = state
    author = identity(claim["attribution"]["author"]["id"])
    reviewer = identity(check["attribution"]["author"]["id"])
    independent = author != reviewer and "unknown" not in (author, reviewer)
    verdict = outcome(results.values())
    return {"units": results, "outcome": verdict, "independent": independent,
            "verifies": independent and verdict == "passed"}


def scoped_records(bundle, defs):
    require(bundle["format"] == "typeset-project/v1", "unsupported bundle")
    src = bundle["source"]
    require(re.fullmatch(r"(?:[0-9a-f]{40}|[0-9a-f]{64})", src["revision"]), "invalid revision")
    claims, checks = keyed(bundle["claims"], "id"), keyed(bundle["checks"], "id")
    require(not claims.keys() & checks.keys(), "claim and check share an ID")
    for kind, rows in [("claim", claims), ("check", checks)]:
        for key, row in rows.items():
            validate(row, defs[kind], defs, key)
            require(row["record"] == kind, "wrong record collection")
            require(row["commit"] == src["revision"] and repository(row["repository"]) == repository(src["repository"]), "record outside requested scope")
            date.fromisoformat(row["at"])
            author = row["attribution"]
            if author["author"]["kind"] != "human":
                require(author.get("model") and author.get("harness"), "missing model or harness")
            if "delegator" in author:
                require(identity(author["delegator"]) != identity(author["author"]["id"]), "self-delegation")
            if kind == "claim":
                keyed(row["units"], "id")
                for ref in row.get("sources", []):
                    evidence(ref)
            else:
                environment(row["environment"])
            seen = {key}
            link = row.get("supersedes")
            while link in rows:
                require(link not in seen, f"{key}: supersession cycle")
                seen.add(link)
                link = rows[link].get("supersedes")
            # A single-revision view may point back to an older revision.
    return claims, checks


def report(bundle, schema):
    claims, checks = scoped_records(bundle, schema["$defs"])
    assessments = {}
    for key, check in checks.items():
        require(check["claim"] in claims, f"{key}: missing referenced claim")
        assessments[key] = assess(claims[check["claim"]], check)
    independent = Counter(row["outcome"] for row in assessments.values() if row["independent"])
    comparable = independent["passed"] + independent["failed"]
    requests = keyed(bundle.get("requests", []), "id")
    decisions = keyed(bundle.get("decisions", []), "id")
    for row in [*requests.values(), *decisions.values()]:
        require(repository(row["repository"]) == repository(bundle["source"]["repository"])
                and row["revision"] == bundle["source"]["revision"], "out-of-scope exchange row")
    durations = {}
    for key, row in requests.items():
        response = row.get("response") or {}
        if response.get("kind") != "returned":
            continue
        started, returned = row.get("createdAt"), response.get("at")
        if type(started) is int and type(returned) is int and returned >= started:
            durations[key] = returned - started
    return {
        "source": bundle["source"], "assessments": assessments,
        "unchecked": sorted(set(claims) - {r["claim"] for r in checks.values()}),
        "coverage": {"comparableChecks": comparable, "disagreed": independent["failed"],
                     "disagreementFraction": independent["failed"] / comparable if comparable else None,
                     "partial": independent["partial"], "notRun": independent["not-run"]},
        "handoffs": {"requests": len(requests), "decisionsReported": len(decisions),
                     "timeToReturnMs": durations, "manualTransfers": None, "founderInterventions": None},
        "authority": "Author IDs and decisions are declared by these records. Resolve signatures and grants independently.",
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path)
    parser.add_argument("--schema", default=SCHEMA, type=Path)
    parser.add_argument("--require-check", metavar="ID", help="return 1 unless this named check independently passed")
    args = parser.parse_args()
    result = report(read(args.bundle), read(args.schema))
    print(json.dumps(result, ensure_ascii=False, indent=2, allow_nan=False))
    if args.require_check:
        return 0 if result["assessments"].get(args.require_check, {}).get("verifies") else 1
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, TypeError, KeyError, AttributeError) as e:
        print(f"typeset review: {e}", file=sys.stderr)
        sys.exit(2)
