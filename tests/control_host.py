"""Run with python3 -B tests/control_host.py from the repository root."""
import asyncio
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src/controls"))
from host import arguments, run_cli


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
        actual = asyncio.run(run_cli(sys.executable, template, {"text": text}))
        self.assertEqual(actual, repr([text]))
        with self.assertRaisesRegex(ValueError, "status 7"):
            asyncio.run(run_cli(sys.executable, ["-c", "raise SystemExit(7)"], {}))

    def test_bounds_output(self):
        with self.assertRaisesRegex(ValueError, "exceeds 1 MiB"):
            asyncio.run(run_cli(sys.executable, ["-c", "print('x' * 1200000)"], {}))


if __name__ == "__main__":
    unittest.main()
