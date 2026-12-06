#!/usr/bin/env python3
"""One operation exposed through both a CLI and a local MCP server."""
import sys


def count_text(text: str, unit: str) -> str:
    if unit not in ("words", "characters"):
        raise ValueError("Choose words or characters")
    count = len(text.split()) if unit == "words" else len(text)
    return f"{count} {unit}"


if __name__ == "__main__":
    if sys.argv[1:] == ["--mcp"]:
        from mcp.server.fastmcp import FastMCP

        server = FastMCP("Text counter")
        server.tool()(count_text)
        server.run()
    elif len(sys.argv) == 4 and sys.argv[1] == "--":
        try:
            print(count_text(*sys.argv[2:]))
        except ValueError as refusal:
            print(refusal, file=sys.stderr)
            sys.exit(3)
    else:
        sys.exit("Usage: counter.py -- TEXT UNIT | --mcp")
