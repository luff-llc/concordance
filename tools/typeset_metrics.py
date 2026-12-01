#!/usr/bin/env python3
"""Record human handoffs locally and report comparable Typeset observation windows."""
import argparse
import json
import os
import re
import sys
import tempfile
from collections import Counter
from datetime import datetime, timezone
from pathlib import Path
from urllib.parse import urlsplit

from typeset_review import SCHEMA, keyed, read, report, repository, require


KINDS = ("manual-transfer", "founder-intervention")
EPOCH = datetime(1970, 1, 1, tzinfo=timezone.utc)


def identifier(value):
    require(isinstance(value, str) and re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]{0,127}", value),
            "expected a stable ID of at most 128 letters, numbers, dots, dashes or underscores")
    return value


def timestamp(value):
    if type(value) is int:
        require(value >= 0, "expected nonnegative epoch milliseconds")
        return value
    require(isinstance(value, str), "expected a timestamp")
    if value.isascii() and value.isdecimal():
        return int(value)
    instant = datetime.fromisoformat(value.replace("Z", "+00:00"))
    require(instant.tzinfo is not None, "timestamp needs a UTC offset")
    elapsed = instant - EPOCH
    require(elapsed.days >= 0 and elapsed.microseconds % 1000 == 0, "expected epoch milliseconds")
    return elapsed.days * 86400000 + elapsed.seconds * 1000 + elapsed.microseconds // 1000


def links(values):
    require(isinstance(values, list) and values, "expected at least one evidence link")
    for value in values:
        require(isinstance(value, str) and value and not any(ch.isspace() for ch in value),
                "invalid evidence link")
        parsed = urlsplit(value)
        require((parsed.scheme in ("https", "http") and parsed.hostname) or
                (parsed.scheme == "urn" and parsed.path), "use a web URL or evidence URN")
    return sorted(set(values))


def store(path, data):
    """Publish complete, immutable records. Concurrent identical retries share one file."""
    fd, name = tempfile.mkstemp(dir=path.parent, prefix=".pending-")
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as output:
            json.dump(data, output, ensure_ascii=False, sort_keys=True, allow_nan=False)
            output.write("\n")
            output.flush()
            os.fsync(output.fileno())
        try:
            os.link(name, path)
        except FileExistsError:
            require(read(path) == data, f"conflicting evidence for {path.name}")
        directory = os.open(path.parent, os.O_RDONLY)
        try:
            os.fsync(directory)
        finally:
            os.close(directory)
    finally:
        os.unlink(name)


class Run:
    def __init__(self, path):
        manifest = read(path)
        require(manifest["format"] == "typeset-metrics-run/v1", "unsupported run format")
        self.id = identifier(manifest["run"])
        self.protocol = identifier(manifest["protocol"])
        self.log = (path.parent / manifest["log"]).resolve()
        self.bundle_path = (path.parent / manifest["bundle"]).resolve()
        bundle = read(self.bundle_path)
        self.review = report(bundle, read(SCHEMA))
        self.source = self.review["source"]
        self.window = tuple(timestamp(manifest["window"][key]) for key in ("start", "end"))
        require(self.window[1] > self.window[0], "empty observation window")
        self.follow_up = manifest.get("followUpMs")
        if self.follow_up is not None:
            require(type(self.follow_up) is int and 0 < self.follow_up <= self.window[1] - self.window[0],
                    "invalid per-request observation duration")
        self.requests = manifest["requests"]
        require(isinstance(self.requests, dict) and self.requests and
                len(set(self.requests.values())) == len(self.requests), "expected distinct request IDs")
        self.exchange = keyed(bundle.get("requests", []), "id")
        for task, request in self.requests.items():
            identifier(task)
            require(request in self.exchange, f"{task} refers to a missing request")
            if self.follow_up is not None:
                start = self.exchange[request].get("createdAt")
                require(type(start) is int and self.window[0] <= start and start + self.follow_up <= self.window[1],
                        f"{task} needs a fully covered per-request window")
        self.sources = links(manifest["sources"])
        self.coverage = manifest["coverage"]
        require(isinstance(self.coverage, dict) and set(self.coverage) == set(KINDS),
                "declare coverage for both human event kinds")
        for declaration in self.coverage.values():
            require(declaration["status"] in ("complete", "partial", "unknown"), "unknown coverage status")
            if declaration["status"] != "unknown" or declaration.get("sources"):
                links(declaration["sources"])
        self.binding = {"format": "typeset-metrics-log/v1", "run": self.id, "protocol": self.protocol,
                        "repository": repository(self.source["repository"]), "revision": self.source["revision"],
                        "windowMs": list(self.window), "followUpMs": self.follow_up, "requests": self.requests}

    def initialize(self):
        self.log.mkdir(mode=0o700, parents=True, exist_ok=True)
        store(self.log / "run.json", self.binding)

    def bound(self):
        require(read(self.log / "run.json") == self.binding, f"{self.id}: log belongs to a different trial")

    def event(self, event_id, request, at, kinds, sources):
        identifier(event_id)
        require(request in self.requests.values(), f"unknown request {request}")
        at = timestamp(at)
        require(self.window[0] <= at < self.window[1], "event outside observation window")
        created = self.exchange[request].get("createdAt")
        require(type(created) is not int or at >= created, "event precedes request creation")
        if self.follow_up is not None:
            require(at < created + self.follow_up, "event outside the per-request observation window")
        require(isinstance(kinds, list) and kinds and set(kinds) <= set(KINDS), "invalid event kinds")
        return {"id": event_id, "run": self.id, "request": request, "at": at,
                "kinds": sorted(set(kinds)), "sources": links(sources)}

    def summary(self):
        self.bound()
        counts = {kind: Counter() for kind in KINDS}
        events = []
        for path in sorted(self.log.glob("event-*.json")):
            row = read(path)
            event = self.event(row["id"], row["request"], row["at"], row["kinds"], row["sources"])
            require(row == event and path.name == f"event-{event['id']}.json", "event provenance mismatch")
            events.append(event)
            for kind in event["kinds"]:
                counts[kind][event["request"]] += 1
        total = len(self.requests)
        human = {}
        for kind in KINDS:
            declaration = self.coverage[kind]
            complete = declaration["status"] == "complete"
            observed = sum(counts[kind].values())
            human[kind] = {"coverage": declaration, "observedEvents": observed,
                           "count": observed if complete else None,
                           "eventsPerRequest": observed / total if complete else None,
                           "byTask": {task: {"request": req, "observedEvents": counts[kind][req],
                                             "count": counts[kind][req] if complete else None}
                                      for task, req in self.requests.items()}}
        elapsed = {}
        starts = {}
        durations = self.review["handoffs"]["timeToReturnMs"]
        for task, req in self.requests.items():
            row = self.exchange[req]
            created = row.get("createdAt")
            starts[task] = (created - self.window[0] if type(created) is int else None)
            response = row.get("response") or {}
            state = response.get("kind", "pending")
            duration = durations.get(req)
            if starts[task] is None:
                status = "creation-time-unknown"
            elif not self.window[0] <= created < self.window[1]:
                status = "created-outside-window"
            elif state == "returned" and duration is not None:
                end = self.window[1] if self.follow_up is None else created + self.follow_up
                status = "returned" if created + duration < end else "return-after-window"
            elif state == "returned":
                status = "return-time-unknown"
            elif state == "unavailable":
                at = response.get("at")
                end = self.window[1] if self.follow_up is None else created + self.follow_up
                status = "unavailable" if type(at) is int and created <= at < end else "unavailability-time-outside-or-unknown"
            else:
                status = state
            elapsed[task] = {"request": req, "status": status, "createdAt": created,
                             "responseAt": response.get("at"), "elapsedMs": duration if status == "returned" else None}
        times = [row["elapsedMs"] for row in elapsed.values() if row["elapsedMs"] is not None]
        return {"run": self.id, "binding": self.binding, "source": self.source, "sources": self.sources,
                "bundle": self.bundle_path.as_uri(), "requests": total, "startOffsetsMs": starts,
                "human": human, "events": events, "elapsed": elapsed, "timedReturns": len(times),
                "meanObservedReturnMs": sum(times) / len(times) if times else None}


def compare(before, after):
    a, b = before["binding"], after["binding"]
    reasons = []
    for key in ("protocol", "repository", "revision"):
        if a[key] != b[key]:
            reasons.append(f"different {key}")
    if set(a["requests"]) != set(b["requests"]):
        reasons.append("different logical requests")
    if a["followUpMs"] != b["followUpMs"]:
        reasons.append("different per-request follow-up")
    elif a["followUpMs"] is None:
        span = a["windowMs"][1] - a["windowMs"][0]
        if span != b["windowMs"][1] - b["windowMs"][0]:
            reasons.append("different observation durations")
        if any(v is None or not 0 <= v < span for v in before["startOffsetsMs"].values()):
            reasons.append("unobserved baseline request start")
        if before["startOffsetsMs"] != after["startOffsetsMs"]:
            reasons.append("different request exposure within window")
    result = {"baseline": before["run"], "candidate": after["run"], "scopeProblems": reasons, "metrics": {}}
    for kind in KINDS:
        x, y = before["human"][kind], after["human"][kind]
        problems = reasons.copy()
        if x["count"] is None or y["count"] is None:
            problems.append("incomplete human event coverage")
        result["metrics"][kind] = {"problems": problems,
                                   "countDelta": None if problems else y["count"] - x["count"],
                                   "eventsPerRequestDelta": None if problems else y["eventsPerRequest"] - x["eventsPerRequest"]}
    problems = reasons.copy()
    if before["timedReturns"] != before["requests"] or after["timedReturns"] != after["requests"]:
        problems.append("incomplete timed returns")
    result["metrics"]["returnTime"] = {
        "problems": problems, "meanMsDelta": None if problems else after["meanObservedReturnMs"] - before["meanObservedReturnMs"],
        "byTaskMsDelta": None if problems else {
            task: after["elapsed"][task]["elapsedMs"] - row["elapsedMs"] for task, row in before["elapsed"].items()}}
    return result


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    subs = cli.add_subparsers(dest="command", required=True)
    for name in ("init", "record", "report"):
        sub = subs.add_parser(name)
        sub.add_argument("manifest", type=Path, nargs="+" if name == "report" else None)
        if name == "record":
            sub.add_argument("--id", required=True)
            sub.add_argument("--request", required=True)
            sub.add_argument("--at", required=True)
            sub.add_argument("--kind", action="append", choices=KINDS, required=True)
            sub.add_argument("--source", action="append", required=True)
        elif name == "report":
            sub.add_argument("--compare", nargs=2, metavar=("BASELINE", "CANDIDATE"))
    args = cli.parse_args()
    if args.command == "report":
        runs = keyed([Run(path).summary() for path in args.manifest], "run")
        result = {"format": "typeset-metrics-report/v1", "runs": runs}
        if args.compare:
            first, second = args.compare
            require(first in runs and second in runs and first != second, "choose two different reported runs")
            result["comparison"] = compare(runs[first], runs[second])
    else:
        run = Run(args.manifest)
        if args.command == "init":
            run.initialize()
            result = run.binding
        else:
            run.bound()
            result = run.event(args.id, args.request, args.at, args.kind, args.source)
            store(run.log / f"event-{args.id}.json", result)
    print(json.dumps(result, ensure_ascii=False, indent=2, allow_nan=False))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, TypeError, KeyError, AttributeError, OverflowError) as error:
        print(f"typeset metrics: {error}", file=sys.stderr)
        sys.exit(2)
