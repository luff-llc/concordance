#!/usr/bin/env python3
"""A control that refuses with its declared code, crashes, or dies from a signal."""
import os
import signal
import sys

mode = sys.argv[2]
if mode == "refuse":
    print("Refused", file=sys.stderr)
    sys.exit(3)
if mode == "crash":
    raise RuntimeError("unhandled failure")
os.kill(os.getpid(), signal.SIGKILL)
