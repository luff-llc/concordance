"""Run with python3 -B tests/control_host.py from the repository root."""
import asyncio
import json
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src/controls"))
from host import arguments, command_args, parameters, run_cli


class Controls(unittest.TestCase):
    def test_typed_fields(self):
        control = {"inputs": [
            {"name": "mode", "type": "string", "label": "Mode", "choices": ["one", "two"]},
            {"name": "count", "type": "integer", "label": "Count"},
            {"name": "all", "type": "boolean", "label": "All"},
        ]}
        values = {"mode": "one", "count": "-12", "all": "false"}
        self.assertEqual(arguments(control, values), {"mode": "one", "count": -12, "all": False})
        for changes in [{"mode": "other"}, {"all": "on"}, {"count": "0.5"}, {"extra": "field"}]:
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                arguments(control, {**values, **changes})
        with self.assertRaises(ValueError):
            arguments(control, {})

    def test_cli_preserves_one_argument_and_reports_exit_status(self):
        text = "two words & punctuation"
        template = ["-c", "import sys; print(repr(sys.argv[1:]))", {"input": "text"}]
        argv = command_args({"argv": template}, {"text": text})
        actual = asyncio.run(run_cli(sys.executable, argv))
        self.assertEqual(actual, repr([text]))
        with self.assertRaisesRegex(ValueError, "status 7"):
            asyncio.run(run_cli(sys.executable, ["-c", "raise SystemExit(7)"]))

    def test_shared_json_tool_invocation(self):
        control = {
            "tool": "reading.saved__items", "argv": ["query", {"use": "tool"}, "--input", "-"],
            "inputs": [
                {"name": "limit", "label": "Limit", "type": "integer"},
                {"name": "cursor", "label": "Cursor", "type": "string", "required": False},
                {"name": "include", "label": "Include deleted", "type": "boolean", "required": False},
            ],
            "arguments": {
                "query": {"shelf": "all", "includeDeleted": {"$input": "include", "default": False}},
                "limit": {"$input": "limit"}, "cursor": {"$input": "cursor"},
            },
        }
        fields = arguments(control, {"limit": "5"})
        args = parameters(control, fields)
        self.assertEqual(args, {"query": {"shelf": "all", "includeDeleted": False}, "limit": 5})
        script = "import json, sys; print(json.dumps([sys.argv[1:], json.load(sys.stdin)]))"
        argv = ["-c", script, *command_args(control, fields)]
        reply = json.loads(asyncio.run(run_cli(sys.executable, argv, args)))
        self.assertEqual(reply, [["query", "reading.saved__items", "--input", "-"], args])

        cursor = 'quoted "cursor" — next page'
        values = arguments(control, {"cursor": cursor, "limit": "50", "include": "true"})
        self.assertEqual(parameters(control, values), {
            "query": {"shelf": "all", "includeDeleted": True}, "limit": 50, "cursor": cursor})

    def test_optional_default_can_encode_explicit_null(self):
        control = {"arguments": {"expect": {"$input": "state", "default": None}}}
        self.assertEqual(parameters(control, {}), {"expect": None})
        self.assertEqual(parameters(control, {"state": "prior"}), {"expect": "prior"})

    def test_bounds_output(self):
        with self.assertRaisesRegex(ValueError, "exceeds 1 MiB"):
            asyncio.run(run_cli(sys.executable, ["-c", "print('x' * 1200000)"]))


if __name__ == "__main__":
    unittest.main()
