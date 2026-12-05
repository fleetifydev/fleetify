import { describe, it, expect } from "vitest";
import { resolveInsideFolders } from "@/lib/path-scope";

// A file path an agent named, checked against the session's folders before
// the app reads it for a preview.

describe("resolveInsideFolders", () => {
  it("keeps a path inside a folder", () => {
    expect(resolveInsideFolders("/work/app/src/a.rs", ["/work/app"])).toBe("/work/app/src/a.rs");
    expect(resolveInsideFolders("/work/app/", ["/work/app"])).toBe("/work/app");
  });

  it("resolves a relative path against the first folder", () => {
    expect(resolveInsideFolders("src/a.rs", ["/work/app/.fleetify-worktrees/s1", "/work/app"]))
      .toBe("/work/app/.fleetify-worktrees/s1/src/a.rs");
    expect(resolveInsideFolders("./src/../b.rs", ["/work/app"])).toBe("/work/app/b.rs");
  });

  it("accepts any of the folders", () => {
    expect(resolveInsideFolders("/work/app/README.md", ["/work/app/.fleetify-worktrees/s1", "/work/app"]))
      .toBe("/work/app/README.md");
  });

  it("refuses a path outside every folder", () => {
    for (const p of [
      "/etc/passwd",
      "/work/app-secrets/.env",
      "/work/app/../app-secrets/.env",
      "/work/app/src/../../other/x",
      "../x",
      "src/../../x",
      "/work",
      "/",
      "",
    ]) {
      expect(resolveInsideFolders(p, ["/work/app"]), p).toBeNull();
    }
  });

  it("refuses everything without a folder", () => {
    expect(resolveInsideFolders("/work/app/a.rs", [])).toBeNull();
    expect(resolveInsideFolders("/work/app/a.rs", [null, undefined, ""])).toBeNull();
    expect(resolveInsideFolders("a.rs", ["  "])).toBeNull();
  });

  it("handles Windows paths, with the drive in any case", () => {
    expect(resolveInsideFolders("C:\\Users\\me\\app\\src\\a.rs", ["C:\\Users\\me\\app"]))
      .toBe("C:/Users/me/app/src/a.rs");
    expect(resolveInsideFolders("c:/users/me/app/x.ts", ["C:\\Users\\me\\app"])).toBe("c:/users/me/app/x.ts");
    expect(resolveInsideFolders("C:\\Users\\me\\other\\x", ["C:\\Users\\me\\app"])).toBeNull();
    expect(resolveInsideFolders("D:\\app\\x", ["C:\\app"])).toBeNull();
    expect(resolveInsideFolders("C:\\app\\..\\..\\x", ["C:\\app"])).toBeNull();
  });
});
