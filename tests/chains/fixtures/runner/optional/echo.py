#!/usr/bin/env python3
"""Print the argument vector this control received."""
import json
import sys

print(json.dumps(sys.argv[1:]))
