#!/usr/bin/env python3
"""Optional Concordance check run inside Ligature's disposable Tawny/Home rehearsal."""
import json
import os
import select
import signal
import subprocess
from pathlib import Path
from urllib.error import HTTPError
from urllib.request import Request, urlopen


def submit(origin, action, binding, values):
    payload = {"id": action, "binding": binding, "values": values}
    request = Request(origin + "/run", data=json.dumps(payload).encode("utf-8"),
                      headers={"Origin": origin, "Content-Type": "application/json"})
    try:
        with urlopen(request, timeout=40) as response:
            return response.status, json.load(response)
    except HTTPError as error:
        return error.code, json.load(error)


def check(origin):
    with urlopen(origin + "/controls", timeout=10) as response:
        listing = json.load(response)
    assert all(row["bindings"] == ["cli", "mcp"] for row in listing)
    assert listing[0]["control"]["requires"] == [{"scope": "reading.saved", "access": "read"}]

    reads = []
    for binding in ("cli", "mcp"):
        status, output = submit(origin, "saved.list-articles", binding, {"shelf": "all"})
        assert status == 200, (binding, status, output)
        reply = json.loads(output)
        assert reply["ok"] and reply["tool"] == "reading.saved__items"
        rows = reply["result"]["value"]["value"]["rows"]
        assert sorted(row["id"] for row in rows) == ["tawny-archived", "tawny-read", "tawny-unread"]
        reads.append(reply)
    assert reads[0] == reads[1], "The CLI and MCP returned different shelf data."

    for binding in ("cli", "mcp"):
        status, refusal = submit(origin, "saved.mark-read", binding, {"id": "tawny-unread"})
        assert status == 422, (binding, status)
        assert any(word in refusal for word in ("notGranted", "outOfScope", "unknown tool")), refusal
    print("Concordance returned the same three articles and both routes refused the write.")


def main():
    if not __debug__:
        raise SystemExit("Run this check with Python assertions enabled.")
    member = os.environ["COLOPHON_MEMBER"]
    if member != "tawny-reader" or os.environ["COLOPHON_ALLOW_LOOPBACK_HTTP"] != "1":
        raise SystemExit("Use the read-only member seeded by the local Tawny rehearsal.")
    catalog = Path(__file__).resolve().parents[1] / "examples/saved-controls"
    binary = os.environ["COLOPHON_BIN"]
    settings = ("COLOPHON_HOME", "COLOPHON_TEST_HOME_PORT", "COLOPHON_ALLOW_LOOPBACK_HTTP")
    argv = [os.environ.get("CONCORDANCE_BIN", "concordance"), "controls", str(catalog), "--serve",
            "--cli", binary, "--cli-arg=--as", "--cli-arg=" + member,
            "--mcp", binary, "--mcp-arg=--as", "--mcp-arg=" + member, "--mcp-arg=mcp"]
    for name in settings:
        argv.extend(["--mcp-env", name])
    # The Rust command and its Python host share a process group for orderly shutdown.
    with subprocess.Popen(argv, stdout=subprocess.PIPE, text=True, start_new_session=True) as host:
        try:
            if not select.select([host.stdout], [], [], 10)[0]:
                raise RuntimeError("The local control host did not report its address.")
            origin = host.stdout.readline().strip().rstrip("/")
            assert origin.startswith("http://127.0.0.1:"), "The local control host did not start."
            check(origin)
        finally:
            if host.poll() is None:
                os.killpg(host.pid, signal.SIGTERM)


if __name__ == "__main__":
    main()
