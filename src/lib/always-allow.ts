/**
 * Whether a permission card offers "Always allow" for `toolName`. Not for
 * the browser's `eval`, which runs any script in whatever page the browser
 * is on: the backend asks about it every time (`never_always_allowed` in
 * `crates/fleetify-backend/src/bridges/permission.rs`, which this mirrors),
 * so its cards offer Allow only. Matched as the agents name it:
 * `mcp__fleet_browser__eval`, `fleet_browser.eval`, `fleet_browser_eval` and
 * the like, in any letter case.
 */
export function canAlwaysAllow(toolName: string): boolean {
  const name = toolName.toLowerCase();
  if (!name.endsWith("eval")) return true;
  const rest = name.slice(0, -"eval".length);
  const server = rest.replace(/[_./:-]+$/, "");
  return !(server.length < rest.length && server.endsWith("fleet_browser"));
}
