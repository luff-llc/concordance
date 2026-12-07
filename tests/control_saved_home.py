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
    grants = {row["id"]: row["control"]["requires"] for row in listing}

    def read(action, tool, values):
        assert grants[action] == [{"scope": "reading.saved", "access": "read"}]
        replies = []
        for binding in ("cli", "mcp"):
            status, output = submit(origin, action, binding, values)
            assert status == 200, (action, binding, status, output)
            reply = json.loads(output)
            assert reply["ok"] and reply["tool"] == "reading.saved__" + tool
            replies.append(reply)
        assert replies[0] == replies[1], f"Different CLI and MCP replies for {action}"
        return replies[0]["result"]["value"]

    shelf = read("saved.list-articles", "items", {"shelf": "all"})["value"]
    assert sorted(row["id"] for row in shelf["rows"]) == ["tawny-archived", "tawny-read", "tawny-unread"]

    item = "tawny-unread"
    global_page = read("saved.list-highlights", "annotations", {})["value"]
    article_page = read("saved.list-highlights", "annotations", {"item": item})["value"]
    assert article_page["rows"] == global_page["rows"]
    thread, = article_page["rows"]
    assert (thread["thread"], thread["item"]) == ("tawny-highlight", item)
    detail = read("saved.read-highlight", "annotation", {"thread": thread["thread"]})["value"]
    head = detail["current"]
    assert head["text"] == "Return to this."
    anchor = head["anchor"]
    assert anchor["quote"] == "saved passage"

    values = {"id": item, "limit": "12"}
    passage = ""
    pages = 0
    while True:
        page = read("saved.read-article", "articleText", values)
        assert page["id"] == item and page["source"] == thread["source"]
        assert page["article"]["metadata"]["title"] == "Unread example"
        assert page["article"]["finalURL"] == "https://reading.example/tawny-unread"
        pages += 1
        for part in page["passages"]:
            assert part["id"] == anchor["passageID"]
            if not passage:
                assert part["sectionLevel"] == 0
            assert part["startUTF16"] == len(passage.encode("utf-16-le")) // 2
            passage += part["text"]
        continuation = page["next"]
        if continuation is None:
            break
        assert continuation["offset"] > int(values.get("offset", "0"))
        assert continuation["offset"] == len(passage.encode("utf-8"))
        values = {key: str(value) for key, value in continuation.items()}
    assert pages > 1 and passage == "A saved passage for the reader."
    encoded = passage.encode("utf-16-le")
    start = 2 * anchor["startUTF16"]
    end = start + 2 * anchor["lengthUTF16"]
    assert encoded[start:end].decode("utf-16-le") == anchor["quote"]

    for binding in ("cli", "mcp"):
        status, refusal = submit(origin, "saved.mark-read", binding, {"id": "tawny-unread"})
        assert status == 422, (binding, status)
        assert any(word in refusal for word in ("notGranted", "outOfScope", "unknown tool")), refusal
    print(f"CLI and MCP forms matched three articles, {pages} retained-text pages, and the anchored quote and note. Both refused the write.")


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
