/**
 * The Antigravity SDK sidecar (`scripts/sidecars/fleet-antigravity-sdk.py`)
 * hands the backend's FLEETIFY_* values, the internal secret among them, to
 * Fleetify's own stdio sidecars and to no other MCP server.
 *
 *   node --test scripts/ci/antigravity-sdk-fleet-env.test.mjs
 *
 * The script is loaded by `python3 -I -B` (no bytecode written) with stand-ins for the
 * `google.antigravity` SDK and for `mcp.client.stdio`, whose `stdio_client`
 * records the environment each server would start with, the way the MCP
 * SDK builds it. Nothing is installed and no server is started. Where
 * `python3` is missing the test skips and says why; CI has it.
 */
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const SCRIPT = fileURLToPath(
  new URL("../sidecars/fleet-antigravity-sdk.py", import.meta.url),
);

const PYTHON_SKIP =
  spawnSync("python3", ["-c", "pass"], { stdio: "ignore" }).status === 0
    ? false
    : "python3 is needed to load the sidecar script, and it isn't on PATH here";

const SECRET = "4f".repeat(32);

const HARNESS = String.raw`
import importlib.util, json, sys, types

started = []

class Params:
    """The MCP SDK's StdioServerParameters, as far as stdio_client uses it."""
    def __init__(self, command, args, env=None):
        self.command, self.args, self.env = command, args, env
    def model_copy(self, update):
        merged = {**vars(self), **update}
        return Params(merged["command"], merged["args"], merged["env"])

def get_default_environment():
    return {"PATH": "/usr/bin"}

def stdio_client(server, errlog=None):
    # What mcp.client.stdio does with the server's env.
    env = ({**get_default_environment(), **server.env}
           if server.env is not None else get_default_environment())
    started.append({"command": server.command, "env": env})
    return "context manager"

def module(name, **attrs):
    m = types.ModuleType(name)
    for k, v in attrs.items():
        setattr(m, k, v)
    sys.modules[name] = m
    return m

ag = module("google.antigravity", Agent=object, LocalAgentConfig=object,
            ModelConfig=object, ModelEntry=object, GeminiConfig=object,
            types=types.SimpleNamespace())
module("google", antigravity=ag)
stdio = module("mcp.client.stdio", stdio_client=stdio_client,
               get_default_environment=get_default_environment)
module("mcp.client", stdio=stdio)
module("mcp")
# A module that imported the name before the patch, as the SDK may have.
runner = module("stand_in_sdk_runner", stdio_client=stdio_client)

spec = importlib.util.spec_from_file_location("fleet_sdk", sys.argv[1])
script = importlib.util.module_from_spec(spec)
spec.loader.exec_module(script)

req = json.loads(sys.argv[2])
script._patch_mcp_stdio_env(script._fleet_env_from(req), script._fleet_commands(req))

stdio.stdio_client(Params("/app/fleet-memory-mcp", []))
runner.stdio_client(Params("node", ["server.js"], {"API_KEY": "k"}))
stdio.stdio_client(Params("/home/u/fleet-memory-mcp", []))
print(json.dumps(started))
`;

function run(request) {
  const out = spawnSync("python3", ["-I", "-B", "-c", HARNESS, SCRIPT, JSON.stringify(request)], {
    encoding: "utf8",
  });
  assert.equal(out.status, 0, out.stderr);
  return JSON.parse(out.stdout.trim().split("\n").pop());
}

test("only the marked fleet sidecar gets the FLEETIFY_* env", { skip: PYTHON_SKIP }, () => {
  const started = run({
    prompt: "x",
    fleet_env: {
      FLEETIFY_SESSION_ID: "sess-1",
      FLEETIFY_BACKEND_URL: "http://127.0.0.1:8862",
      FLEETIFY_INTERNAL_SECRET: SECRET,
      PATH: "/not/a/fleet/value",
    },
    mcp_servers: [
      { name: "fleet_memory", transport: "stdio", command: "/app/fleet-memory-mcp", args: [], fleet: true },
      { name: "local", transport: "stdio", command: "node", args: ["server.js"] },
      // A user's server under a fleet-looking name, not marked by the bridge.
      { name: "fleet_custom", transport: "stdio", command: "/home/u/fleet-memory-mcp", args: [] },
    ],
  });

  assert.deepEqual(started[0], {
    command: "/app/fleet-memory-mcp",
    env: {
      PATH: "/usr/bin",
      FLEETIFY_SESSION_ID: "sess-1",
      FLEETIFY_BACKEND_URL: "http://127.0.0.1:8862",
      FLEETIFY_INTERNAL_SECRET: SECRET,
    },
  });
  assert.deepEqual(started[1], {
    command: "node",
    env: { PATH: "/usr/bin", API_KEY: "k" },
  });
  assert.deepEqual(started[2], {
    command: "/home/u/fleet-memory-mcp",
    env: { PATH: "/usr/bin" },
  });
  for (const server of started.slice(1)) {
    assert.ok(!JSON.stringify(server).includes(SECRET), `${server.command} got the secret`);
  }
});

test("without fleet_env no server gets anything", { skip: PYTHON_SKIP }, () => {
  const started = run({
    prompt: "x",
    mcp_servers: [
      { name: "fleet_memory", transport: "stdio", command: "/app/fleet-memory-mcp", args: [], fleet: true },
    ],
  });
  assert.deepEqual(started[0].env, { PATH: "/usr/bin" });
});
