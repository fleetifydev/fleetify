import { describe, expect, it } from "vitest";
import { readCachedUser } from "@/lib/cached-user";

describe("readCachedUser", () => {
  it("returns the stored user", () => {
    const raw = JSON.stringify({ id: "u1", name: "Ada", email: "ada@example.com" });
    expect(readCachedUser(raw)).toEqual({ id: "u1", name: "Ada", email: "ada@example.com" });
  });

  it("returns null when nothing usable is stored", () => {
    expect(readCachedUser(null)).toBeNull();
    expect(readCachedUser("")).toBeNull();
    expect(readCachedUser("not json")).toBeNull();
    expect(readCachedUser("null")).toBeNull();
    expect(readCachedUser(JSON.stringify({ name: "no id" }))).toBeNull();
    expect(readCachedUser(JSON.stringify({ id: "" }))).toBeNull();
  });

  it("fills missing name and email with empty strings", () => {
    expect(readCachedUser(JSON.stringify({ id: "u1" }))).toEqual({ id: "u1", name: "", email: "" });
  });
});
