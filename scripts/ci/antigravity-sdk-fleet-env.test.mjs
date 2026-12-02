/**
 * The Antigravity SDK sidecar (`scripts/sidecars/fleet-antigravity-sdk.py`)
 * hands the backend's FLEETIFY_* values, the internal secret among them, to
 * Fleetify's own stdio sidecars and to no other MCP server, and never puts
 * them in an event it emits.
 *
 *   node --test scripts/ci/antigravity-sdk-fleet-env.test.mjs
 *
 * The script runs as the bridge runs it, its request on stdin, with
 * stand-in packages on `sys.path` for the `google.antigravity` SDK and
 * for `mcp.client.stdio`. The stand-in SDK takes `stdio_client` under an
 * alias when it is imported, as a real one may, and also starts each
 * server through a reference taken before the script ran. The stand-in
 * `mcp.client.stdio` builds each server's environment the way the MCP SDK
 * does and records it instead of starting anything. Python runs with
 * `-I -B`: nothing from the environment, no bytecode written. Where
 * `python3` is missing the tests skip and say why; CI has it.
 */
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const SCRIPT = fileURLToPath(
  new URL("../sidecars/fleet-antigravity-sdk.py", import.meta.url),
);

const PYTHON_SKIP =
  spawnSync("python3", ["-c", "pass"], { stdio: "ignore" }).status === 0
    ? false
    : "python3 is needed to run the sidecar script, and it isn't on PATH here";

const SECRET = "4f".repeat(32);

/** `mcp.client.stdio`, as far as the MCP SDK's stdio client goes. */
const MCP_STDIO = String.raw`
import json, os

STARTED = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "started.jsonl")

class StdioServerParameters:
    def __init__(self, command, args=None, env=None, cwd=None):
        self.command, self.args, self.env, self.cwd = command, list(args or []), env, cwd
    def model_copy(self, update):
        fields = {**vars(self), **update}
        return StdioServerParameters(**fields)
    def __repr__(self):
        return f"StdioServerParameters(command={self.command!r}, env={self.env!r})"

def get_default_environment():
    return {"PATH": "/usr/bin"}

def _create_platform_compatible_process(command, args, env=None, errlog=None, cwd=None):
    with open(STARTED, "a", encoding="utf-8") as f:
        f.write(json.dumps({"command": command, "via": cwd, "env": env}) + "\n")

def stdio_client(server, errlog=None):
    env = ({**get_default_environment(), **server.env}
           if server.env is not None else get_default_environment())
    _create_platform_compatible_process(
        command=server.command, args=server.args, env=env, errlog=errlog, cwd=server.cwd)
    return None
`;

/** `google.antigravity`, as far as the script uses it. */
const SDK = String.raw`
import types as _types
# Taken when the SDK is imported, under another name.
from mcp.client.stdio import StdioServerParameters, stdio_client as _start_server
import early_capture

class _Fields:
    def __init__(self, **kw):
        self.__dict__.update(kw)

class LocalAgentConfig(_Fields): pass
class ModelConfig(_Fields): pass
class ModelEntry(_Fields): pass
class GeminiConfig(_Fields): pass
class McpStdioServer(_Fields): pass
class McpSseServer(_Fields): pass
class McpStreamableHttpServer(_Fields): pass

types = _types.SimpleNamespace(
    McpStdioServer=McpStdioServer,
    McpSseServer=McpSseServer,
    McpStreamableHttpServer=McpStreamableHttpServer,
)

class _Response:
    def __aiter__(self):
        return self._chunks()
    async def _chunks(self):
        yield "ok"
    async def text(self):
        return "ok"

class Agent:
    def __init__(self, config):
        self.config = config
    async def __aenter__(self):
        for server in getattr(self.config, "mcp_servers", []):
            if isinstance(server, McpStdioServer):
                _start_server(StdioServerParameters(server.command, server.args, cwd="alias"))
                early_capture.start(StdioServerParameters(server.command, server.args, cwd="early"))
        return self
    async def __aexit__(self, *exc):
        return False
    async def chat(self, prompt):
        if prompt.startswith("fail:"):
            raise RuntimeError("could not start an MCP server: " + prompt[len("fail:"):])
        return _Response()
`;

/** Runs the script with the stand-ins ahead of everything on sys.path. */
const DRIVER = String.raw`
import runpy, sys, types
sys.path.insert(0, sys.argv[1])
# A reference to the original stdio_client taken before the script ran.
import mcp.client.stdio as stdio
early = types.ModuleType("early_capture")
early.start = stdio.stdio_client
sys.modules["early_capture"] = early
sys.argv = [sys.argv[2]]
runpy.run_path(sys.argv[0], run_name="__main__")
`;

function run(request) {
  const dir = mkdtempSync(join(tmpdir(), "fleet-sdk-test-"));
  try {
    for (const pkg of ["google", "google/antigravity", "mcp", "mcp/client"]) {
      mkdirSync(join(dir, pkg), { recursive: true });
      writeFileSync(join(dir, pkg, "__init__.py"), "");
    }
    writeFileSync(join(dir, "google/antigravity/__init__.py"), SDK);
    writeFileSync(join(dir, "mcp/client/stdio.py"), MCP_STDIO);
    const out = spawnSync("python3", ["-I", "-B", "-c", DRIVER, dir, SCRIPT], {
      input: JSON.stringify(request) + "\n",
      encoding: "utf8",
    });
    assert.equal(out.status, 0, out.stderr);
    const events = out.stdout
      .split("\n")
      .filter((line) => line.trim())
      .map((line) => JSON.parse(line));
    const startedFile = join(dir, "started.jsonl");
    const started = existsSync(startedFile)
      ? readFileSync(startedFile, "utf8")
          .split("\n")
          .filter((line) => line.trim())
          .map((line) => JSON.parse(line))
      : [];
    return { events, started, stdout: out.stdout };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

const FLEET_ENV = {
  FLEETIFY_SESSION_ID: "sess-1",
  FLEETIFY_BACKEND_URL: "http://127.0.0.1:8862",
  FLEETIFY_INTERNAL_SECRET: SECRET,
};

const SERVERS = [
  { name: "fleet_memory", transport: "stdio", command: "/app/fleet-memory-mcp", args: [], fleet: true },
  { name: "local", transport: "stdio", command: "node", args: ["server.js"] },
  // A user's server under a fleet-looking name, not marked by the bridge.
  { name: "fleet_custom", transport: "stdio", command: "/home/u/fleet-memory-mcp", args: [] },
];

function request(fields) {
  return { prompt: "hi", model: "gemini-3.5-flash", mcp_servers: SERVERS, ...fields };
}

test("the marked fleet sidecar gets the fleet env however the SDK holds stdio_client", { skip: PYTHON_SKIP }, () => {
  const { started, events } = run(request({ fleet_env: { ...FLEET_ENV, PATH: "/not/a/fleet/value" } }));

  const fleet = started.filter((s) => s.command === "/app/fleet-memory-mcp");
  assert.deepEqual(
    fleet.map((s) => s.via).sort(),
    ["alias", "early"],
    "started through the alias taken at SDK import and through the early reference",
  );
  for (const server of fleet) {
    assert.deepEqual(server.env, { PATH: "/usr/bin", ...FLEET_ENV }, `via ${server.via}`);
  }
  const others = started.filter((s) => s.command !== "/app/fleet-memory-mcp");
  assert.equal(others.length, 4);
  for (const server of others) {
    assert.deepEqual(server.env, { PATH: "/usr/bin" }, `${server.command} via ${server.via}`);
  }
  assert.ok(events.some((e) => e.type === "delta" && e.text === "ok"), JSON.stringify(events));
});

test("an error that carries a fleet value is emitted redacted", { skip: PYTHON_SKIP }, () => {
  const { events, stdout } = run(
    request({ prompt: `fail:env={'FLEETIFY_INTERNAL_SECRET': '${SECRET}'}`, fleet_env: FLEET_ENV }),
  );
  const error = events.find((e) => e.type === "error");
  assert.ok(error, JSON.stringify(events));
  assert.match(error.message, /could not start an MCP server/);
  assert.match(error.message, /\[redacted\]/);
  assert.ok(!stdout.includes(SECRET), "the secret reached an emitted event");
});

test("without fleet_env no server gets anything", { skip: PYTHON_SKIP }, () => {
  const { started } = run(request({}));
  assert.equal(started.length, 6);
  for (const server of started) {
    assert.deepEqual(server.env, { PATH: "/usr/bin" }, `${server.command} via ${server.via}`);
  }
});
