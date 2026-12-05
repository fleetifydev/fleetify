import { describe, expect, it } from "vitest";
import { imageOfOutput, shortenFleetPath } from "../message-content";

describe("shortenFleetPath", () => {
  it("strips the worktree prefix from a path", () => {
    expect(shortenFleetPath("read /Users/me/.fleetify-worktrees/0a1b2c3d-1111/src/app.ts ok")).toBe("read src/app.ts ok");
  });

  it("strips the clone prefix from a path", () => {
    expect(shortenFleetPath("cat /Users/me/.fleetify/clones/github.com/acme/web/app/config.py")).toBe("cat app/config.py");
  });

  it("leaves text without those paths alone", () => {
    expect(shortenFleetPath("npm test passed")).toBe("npm test passed");
  });

  // A base64 image an agent read is one 100 KB "word" with slashes in it. The old pattern scanned it from every
  // position (~10^10 steps) and a session holding a few of them froze the app for minutes.
  it("stays fast on a long run with no spaces, even when it mentions a clone path", () => {
    const b64 = Array.from({ length: 100_000 }, (_, i) => "AbC+/9xY"[i % 8]).join("");
    const t0 = performance.now();
    expect(shortenFleetPath(`{"source":{"data":"${b64}"}}`)).toContain(b64.slice(0, 64));
    expect(shortenFleetPath(`/clones/ ${b64}`)).toContain(b64.slice(0, 64));
    expect(performance.now() - t0).toBeLessThan(200);
  });
});

describe("imageOfOutput", () => {
  it("turns a picture a Read returned into a data URL", () => {
    const out = JSON.stringify({ source: { data: "A".repeat(200), media_type: "image/jpeg", type: "base64" }, type: "image" });
    expect(imageOfOutput(out)).toBe(`data:image/jpeg;base64,${"A".repeat(200)}`);
  });
  it("leaves file text and other JSON alone", () => {
    expect(imageOfOutput("     1→import x from 'y'")).toBeNull();
    expect(imageOfOutput(JSON.stringify({ type: "image", source: { type: "url", url: "https://x/y.png" }, pad: "p".repeat(80) }))).toBeNull();
    expect(imageOfOutput(undefined)).toBeNull();
  });
});
