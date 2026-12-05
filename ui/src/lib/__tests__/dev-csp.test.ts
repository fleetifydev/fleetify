/**
 * The dev server's Content-Security-Policy (`vite.config.ts`): the release
 * policy the backend serves the UI with (`crates/fleetify-backend/src/ui.rs`),
 * plus what Vite's dev server needs.
 */
import { describe, expect, it } from "vitest";

import { devContentSecurityPolicy, posthogOrigin } from "@/lib/dev-csp";

/** The policy as `directive → sources`. */
function parse(policy: string): Map<string, string[]> {
  return new Map(
    policy
      .split(";")
      .map((d) => d.trim().split(/\s+/))
      .filter((parts) => parts[0])
      .map(([name, ...sources]) => [name, sources]),
  );
}

describe("devContentSecurityPolicy", () => {
  const policy = parse(devContentSecurityPolicy(3017, "https://eu.i.posthog.com"));

  it("keeps the release policy's limits", () => {
    expect(policy.get("default-src")).toEqual(["'self'"]);
    expect(policy.get("object-src")).toEqual(["'none'"]);
    expect(policy.get("base-uri")).toEqual(["'none'"]);
    expect(policy.get("form-action")).toEqual(["'none'"]);
    expect(policy.get("frame-ancestors")).toEqual(["'none'"]);
    expect(policy.get("worker-src")).toEqual(["'none'"]);
    expect(policy.get("img-src")).toEqual(["'self'", "data:", "https:"]);
    expect(policy.get("frame-src")).toEqual([
      "http://localhost:*",
      "http://127.0.0.1:*",
      "https://localhost:*",
      "https://127.0.0.1:*",
    ]);
    expect(policy.get("report-uri")).toEqual(["/api/csp-report"]);
  });

  it("lets Vite run its inline React Refresh preamble, and nothing from elsewhere", () => {
    expect(policy.get("script-src")).toEqual(["'self'", "'wasm-unsafe-eval'", "'unsafe-inline'"]);
  });

  it("reaches the dev server's own sockets, the IPC and analytics only", () => {
    expect(policy.get("connect-src")).toEqual([
      "'self'",
      "ipc:",
      "http://ipc.localhost",
      "ws://localhost:3017",
      "ws://127.0.0.1:3017",
      "https://eu.i.posthog.com",
    ]);
  });
});

describe("posthogOrigin", () => {
  it("is the origin of the host the renderer sends to, else the default", () => {
    expect(posthogOrigin("https://eu.i.posthog.com/")).toBe("https://eu.i.posthog.com");
    expect(posthogOrigin("https://ph.example.com:8443/path")).toBe("https://ph.example.com:8443");
    for (const unusable of [undefined, "", "not a url", "ftp://ph.example.com", "javascript:alert(1)"]) {
      expect(posthogOrigin(unusable), String(unusable)).toBe("https://eu.i.posthog.com");
    }
  });
});
