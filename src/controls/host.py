"""Loopback reference host for a validated Concordance controls manifest."""
import asyncio
import json
import os
import re
import shutil
import signal
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

MAX_REQUEST = 64 * 1024
MAX_OUTPUT = 1024 * 1024
TIMEOUT = 30


def arguments(control, values):
    fields = control["inputs"]
    if not isinstance(values, dict) or values.keys() - {f["name"] for f in fields}:
        raise ValueError("The submitted fields differ from this control.")
    args = {}
    for field in fields:
        if field["name"] not in values and not field.get("required", True):
            continue
        value = values.get(field["name"])
        if not isinstance(value, str) or not value or "\0" in value:
            raise ValueError(f'Enter a value for {field["label"]}.')
        if "choices" in field and value not in field["choices"]:
            raise ValueError(f'Choose a listed value for {field["label"]}.')
        if field["type"] == "integer":
            if not re.fullmatch(r"-?[0-9]+", value):
                raise ValueError(f'{field["label"]} requires a whole number.')
            value = int(value)
        elif field["type"] == "boolean":
            if value not in ("true", "false"):
                raise ValueError(f'{field["label"]} requires true or false.')
            value = value == "true"
        args[field["name"]] = value
    return args


def parameters(control, fields):
    """Shape the transport-independent JSON object once for either binding."""
    if "arguments" not in control:
        return fields
    missing = object()

    def resolve(value):
        if isinstance(value, dict):
            if "$input" in value:
                return fields.get(value["$input"], value.get("default", missing))
            result = {}
            for key, template in value.items():
                child = resolve(template)
                if child is not missing:
                    result[key] = child
            return result
        if isinstance(value, list):
            return [resolve(item) for item in value]
        return value

    return resolve(control["arguments"])


def command_args(control, fields):
    argv = []
    for item in control["argv"]:
        if isinstance(item, str):
            argv.append(item)
        elif "use" in item:
            argv.append(control["tool"])
        elif "flag" in item:
            if item["input"] in fields:
                value = fields[item["input"]]
                argv += [item["flag"], json.dumps(value) if isinstance(value, bool) else str(value)]
        else:
            value = fields[item["input"]]
            argv.append(json.dumps(value) if isinstance(value, bool) else str(value))
    return argv


async def run_cli(executable, argv, stdin=None):
    process = await asyncio.create_subprocess_exec(
        executable, *argv, stdin=asyncio.subprocess.PIPE if stdin is not None else asyncio.subprocess.DEVNULL,
        stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.STDOUT,
        start_new_session=os.name == "posix",
    )
    output = bytearray()
    try:
        if stdin is not None:
            process.stdin.write(json.dumps(stdin, ensure_ascii=False).encode("utf-8"))
            process.stdin.close()
        while True:
            chunk = await process.stdout.read(65536)
            if not chunk:
                break
            output.extend(chunk)
            if len(output) > MAX_OUTPUT:
                raise ValueError("Command output exceeds 1 MiB.")
        status = await process.wait()
    except BaseException:
        # A descendant can still hold stdout after the original command exits.
        try:
            if os.name == "posix":
                os.killpg(process.pid, signal.SIGKILL)
            elif process.returncode is None:
                process.kill()
        except ProcessLookupError:
            pass
        try:
            await asyncio.wait_for(process.communicate(), timeout=1)
        except asyncio.TimeoutError:
            pass
        raise
    message = output.decode(errors="replace").rstrip("\n")
    if status:
        raise ValueError(f"Command exited with status {status}.\n{message}")
    return message


async def run_mcp(executable, startup, environment, tool, args):
    from mcp import ClientSession, McpError, StdioServerParameters
    from mcp.client.stdio import stdio_client

    params = StdioServerParameters(command=executable, args=startup, env=environment)
    refusal = None
    async with stdio_client(params) as streams:
        async with ClientSession(*streams) as session:
            try:
                await session.initialize()
                result = await session.call_tool(tool, args)
            except McpError as error:
                # Leave both SDK task groups normally to preserve the protocol error.
                refusal = error
    if refusal is not None:
        raise ValueError(f"MCP error {refusal.error.code}: {refusal}") from refusal
    parts = [block.text if block.type == "text" else block.model_dump_json(by_alias=True)
             for block in result.content]
    if not parts and result.structuredContent is not None:
        parts.append(json.dumps(result.structuredContent, ensure_ascii=False, indent=2))
    message = "\n".join(parts)
    if len(message.encode()) > MAX_OUTPUT:
        raise ValueError("Tool output exceeds 1 MiB.")
    if result.isError:
        raise ValueError(message or "The tool reported an error.")
    return message


def serve(config):
    controls = {row["id"]: row["control"] for row in config["manifest"]["controls"]}
    executables = {}
    for kind in ("cli", "mcp"):
        if config.get(kind):
            executable = shutil.which(config[kind])
            if not executable:
                sys.exit(f'Cannot find {kind.upper()} executable: {config[kind]}')
            executables[kind] = executable
    environment = {}
    for name in config["mcp_env"]:
        if name not in os.environ:
            sys.exit(f"The requested MCP environment variable {name} is unset.")
        environment[name] = os.environ[name]
    if "mcp" in executables:
        try:
            from mcp import ClientSession
        except ImportError:
            sys.exit("The MCP adapter requires the mcp v1 Python SDK. See docs/controls.md.")

    def bindings(control):
        return [kind for kind, key in (("cli", "argv"), ("mcp", "tool"))
                if kind in executables and key in control]

    listing = [dict(row, bindings=bindings(row["control"])) for row in config["manifest"]["controls"]]
    busy = threading.Lock()

    class Handler(BaseHTTPRequestHandler):
        def send(self, status, content_type, data):
            self.send_response(status)
            self.send_header("Content-Type", content_type)
            self.send_header("Content-Length", str(len(data)))
            self.send_header("Cache-Control", "no-store")
            self.send_header("X-Content-Type-Options", "nosniff")
            self.send_header("Content-Security-Policy", "default-src 'none'; script-src 'self'; "
                             "style-src 'unsafe-inline'; connect-src 'self'; frame-ancestors 'none'; "
                             "base-uri 'none'; form-action 'none'")
            self.end_headers()
            self.wfile.write(data)

        def reply(self, status, data):
            self.send(status, "application/json", json.dumps(data).encode())

        def valid_host(self):
            return self.headers.get("Host") == address

        def do_GET(self):
            if not self.valid_host():
                return self.reply(403, "Unexpected host.")
            if self.path == "/":
                self.send(200, "text/html; charset=utf-8", config["html"].encode())
            elif self.path == "/controls.js":
                self.send(200, "text/javascript; charset=utf-8", config["script"].encode())
            elif self.path == "/controls":
                self.reply(200, listing)
            else:
                self.reply(404, "Unknown path.")

        def do_POST(self):
            if not self.valid_host() or self.headers.get("Origin") != f"http://{address}":
                return self.reply(403, "Use the local control page.")
            if self.path != "/run":
                return self.reply(404, "Unknown path.")
            if self.headers.get_content_type() != "application/json":
                return self.reply(415, "Expected JSON.")
            try:
                size = int(self.headers.get("Content-Length", "0"))
                if not 0 < size <= MAX_REQUEST:
                    return self.reply(413, "Expected a request of at most 64 KiB.")
                request = json.loads(self.rfile.read(size))
                control = controls[request["id"]]
                kind = request["binding"]
                if kind not in bindings(control):
                    raise ValueError("This binding is unavailable.")
                fields = arguments(control, request["values"])
                args = parameters(control, fields)
            except (TypeError, ValueError, KeyError) as error:
                return self.reply(400, str(error))
            if not busy.acquire(blocking=False):
                return self.reply(409, "Another action is running.")
            try:
                if kind == "cli":
                    argv = config["cli_args"] + command_args(control, fields)
                    stdin = args if control.get("stdin") == "arguments" else None
                    call = run_cli(executables[kind], argv, stdin)
                else:
                    call = run_mcp(executables[kind], config["mcp_args"], environment, control["tool"], args)
                result = asyncio.run(asyncio.wait_for(call, TIMEOUT))
            except asyncio.TimeoutError:
                return self.reply(504, f"Action timed out after {TIMEOUT} seconds.")
            except Exception as error:
                return self.reply(422, str(error))
            finally:
                busy.release()
            self.reply(200, result or "Completed.")

    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        address = f"127.0.0.1:{server.server_port}"
        print(f"http://{address}/", flush=True)
        try:
            server.serve_forever()
        except KeyboardInterrupt:
            pass


if __name__ == "__main__":
    serve(json.load(sys.stdin))
