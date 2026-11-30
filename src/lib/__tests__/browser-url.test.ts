import { describe, expect, it } from "vitest";
import { browserUrlAllowed } from "@/lib/browser-url";

// The app as a release build serves it: from its backend on 8765.
const APP = "http://127.0.0.1:8765";

describe("browserUrlAllowed", () => {
  it("opens web pages, dev servers and the LAN", () => {
    for (const url of [
      "https://example.com/",
      "http://example.com:8080/a?b=1#c",
      "http://localhost:5173/",
      "http://127.0.0.1:8080/",
      "http://[::1]:4000/",
      "http://192.168.1.10/",
      "about:blank",
    ]) {
      expect(browserUrlAllowed(url, APP), url).toBe(true);
    }
  });

  it("opens http, https and about:blank only", () => {
    for (const url of [
      "file:///etc/passwd",
      "data:text/html,hi",
      "javascript:alert(1)",
      "blob:https://example.com/0b6f0d4e",
      "about:srcdoc",
      "ftp://example.com/",
      "chrome://settings",
      "view-source:https://example.com/",
      "not a url",
      "",
    ]) {
      expect(browserUrlAllowed(url, APP), url).toBe(false);
    }
  });

  it("never opens link-local or cloud metadata addresses", () => {
    for (const url of [
      "http://169.254.169.254/latest/meta-data/",
      "http://2852039166/",
      "http://0xa9.0xfe.0xa9.0xfe/",
      "http://[::ffff:169.254.169.254]/",
      "http://[fe80::1]/",
      "http://[fd00:ec2::254]/",
      "http://metadata.google.internal/computeMetadata/v1/",
      "http://METADATA.GOOGLE.INTERNAL./",
    ]) {
      expect(browserUrlAllowed(url, APP), url).toBe(false);
    }
  });

  it("never opens the app's own origin, nor another loopback name on its port", () => {
    for (const url of [
      "http://127.0.0.1:8765/",
      "http://localhost:8765/api/fs/dir",
      "http://0.0.0.0:8765/",
      "http://[::1]:8765/",
    ]) {
      expect(browserUrlAllowed(url, APP), url).toBe(false);
    }
    // A debug build serves the app from the dev server.
    expect(browserUrlAllowed("http://localhost:3000/", "http://localhost:3000")).toBe(false);
    // The same port on another machine is someone else's.
    expect(browserUrlAllowed("http://192.168.1.10:8765/", APP)).toBe(true);
  });
});
