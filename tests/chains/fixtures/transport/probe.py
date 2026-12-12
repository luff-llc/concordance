#!/usr/bin/env python3
"""Finite inputs for the runner's deadline, output allowance and child environment."""
import json
import os
from pathlib import Path
import sys
import time

mode = sys.argv[1]
if mode == "delay":
    time.sleep(1.5)
elif mode == "output":
    sys.stderr.buffer.write(b"." * (1024 * 1024 + 1))
elif mode == "environment":
    allowed = {"/usr/bin", "/bin", str(Path(__file__).parent), str(Path(sys.executable).parent)}
    print(json.dumps({
        "home_is_work_directory": Path(os.environ["HOME"]).samefile(Path.cwd()),
        "locale": os.environ["LC_ALL"],
        "timezone": os.environ["TZ"],
        "path_is_limited": set(os.environ["PATH"].split(os.pathsep)) <= allowed,
    }))
else:
    raise ValueError("unknown probe")
