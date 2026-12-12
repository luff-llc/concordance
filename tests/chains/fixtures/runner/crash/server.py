#!/usr/bin/env python3
"""Small stdio MCP fixture. Model the result returned by an SDK on a tool crash."""
import json
import sys


for line in sys.stdin:
    request = json.loads(line)
    if "id" not in request:
        continue
    if request["method"] == "initialize":
        result = {
            "protocolVersion": request["params"]["protocolVersion"],
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "fixture", "version": "1"},
        }
    elif request["method"] == "tools/call":
        try:
            if request["params"]["arguments"]["mode"] == "crash":
                raise RuntimeError("fixture crash")
            result = {"isError": True, "structuredContent": {"code": "refused"}, "content": []}
        except RuntimeError as error:
            result = {"isError": True, "content": [{"type": "text", "text": str(error)}]}
    else:
        raise ValueError("unexpected fixture method")
    print(json.dumps({"jsonrpc": "2.0", "id": request["id"], "result": result}), flush=True)
