#!/usr/bin/env python3
"""Finite inputs for the runner's execution limits and child environment."""
import fcntl
import json
import os
from pathlib import Path
import subprocess
import sys
import time


def probe(mode, mcp=False):
    if mode == "delay":
        time.sleep(1.5)
        return None
    if mode == "output":
        sys.stdout.buffer.write(b"." * (1024 * 1024 + 1))
        return None
    if mode == "stderr-output":
        sys.stderr.buffer.write(b"." * (1024 * 1024 + 1))
        return None
    if mode == "environment":
        home = Path.home().resolve()
        cwd = Path.cwd()
        source = Path(__file__).resolve().parent
        allowed = {"/usr/bin", "/bin", str(Path(__file__).parent), str(Path(sys.executable).parent)}
        Path("previous-home").write_text(str(home))
        cache = home / "example.cache"
        cache.mkdir()
        (cache / "entry").touch()
        sentinel = cwd / "link-target"
        sentinel.mkdir(mode=0o500)
        (cache / "work-link").symlink_to(sentinel, target_is_directory=True)
        cache.chmod(0o555)
        if mcp:
            # The next step can acquire this lock only after the helper exits.
            # Its lifetime is capped even if the runner fails to clean it up.
            with open("helper.lock", "w") as lock:
                fcntl.flock(lock, fcntl.LOCK_EX)
                subprocess.Popen(
                    ["/bin/sleep", "5"], start_new_session=True, pass_fds=(lock.fileno(),),
                    stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                )
        return {
            "home_is_separate": home != cwd and cwd not in home.parents and home not in cwd.parents,
            "outside_source": all(p != source and source not in p.parents for p in [cwd, home]),
            "locale": os.environ["LC_ALL"],
            "timezone": os.environ["TZ"],
            "path_is_limited": set(os.environ["PATH"].split(os.pathsep)) <= allowed,
        }
    if mode == "verify-cleanup":
        previous = Path(Path("previous-home").read_text())
        if mcp:
            # Process-group cleanup sends a signal; give the kernel a short
            # interval to close the signalled child's descriptors.
            with open("helper.lock") as lock:
                until = time.monotonic() + 0.5
                while True:
                    try:
                        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                        break
                    except BlockingIOError:
                        if time.monotonic() >= until:
                            return False
                        time.sleep(0.01)
        return (
            not previous.exists()
            and not (Path.home() / "example.cache").exists()
            and Path("link-target").stat().st_mode & 0o700 == 0o500
        )
    raise ValueError("unknown probe")


if sys.argv[1] == "--mcp":
    print("fixture-private-stderr", file=sys.stderr, flush=True)
    for line in sys.stdin:
        request = json.loads(line)
        if "id" not in request:
            continue
        if request["method"] == "initialize":
            result = {
                "protocolVersion": request["params"]["protocolVersion"],
                "capabilities": {"tools": {}}, "serverInfo": {"name": "probe", "version": "1"},
            }
        elif request["method"] == "tools/call":
            value = probe(request["params"]["arguments"]["mode"], mcp=True)
            result = {"content": [], "structuredContent": {"result": value}}
        else:
            raise ValueError("unexpected MCP method")
        print(json.dumps({"jsonrpc": "2.0", "id": request["id"], "result": result}), flush=True)
else:
    print(json.dumps(probe(sys.argv[1])))
