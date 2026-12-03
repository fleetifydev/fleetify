import { describe, it, expect } from "vitest";
import { lastOutputLine, parseLoginOutput } from "../cli-login-output";

// Real output, captured from each CLI's login run without a terminal
// (2026-11-28); OAuth parameters shortened.
const CLAUDE =
  "Opening browser to sign in…\n" +
  "If the browser didn't open, visit:\n" +
  "https://claude.ai/oauth/authorize?z-Aj-lq2T2zvbx9Sr5Yug62AfUJGeIRuPfFlCDVBELBfE\n" +
  "Paste code here if prompted > ";
const CODEX =
  "Starting local login server on http://localhost:1455.\n" +
  "If your browser did not open, navigate to this URL to authenticate:\n\n" +
  "https://auth.openai.com/oauth/authorize?response_type=code&client_id=app_x&redirect_uri=http%3A%2F%2Flocalhost%3A1455%2Fauth%2Fcallback&state=s\n\n" +
  "On a remote or headless machine? Use `codex login --device-auth` instead.\n";
const GROK =
  "\nTo sign in, open this URL in your browser:\n\n" +
  "  https://accounts.x.ai/oauth2/device?user_code=VQSW-NV6S\n\n" +
  "Confirm this code in your browser:\n\n  VQSW-NV6S\n\n" +
  "Only continue with a code you requested. Don't share it with anyone.\n\nWaiting for authorization...\n";
// From the kimi-code 2.8 and Copilot CLI sources / docs.
const KIMI =
  "\nOpening browser for Kimi device login: https://www.kimi.com/device?code=ABCD1234\n" +
  "If the browser did not open, paste the URL above and enter code: ABCD1234\n" +
  "Code expires in 600s.\nWaiting for authorization to complete…\n";
const COPILOT =
  "To authenticate, visit https://github.com/login/device and enter code 1234-5678\nWaiting for authorization...\n";
// agy under a terminal: its Google sign-in page (a PKCE challenge in it),
// then a paste prompt.
const AGY =
  "\x1b[?25lAuthentication required. Please visit the URL to log in:\r\n" +
  "  https://accounts.google.com/o/oauth2/auth?client_id=681255809395-x.apps.googleusercontent.com" +
  "&code_challenge=ab-K9QF-2BQ7-cd&redirect_uri=http%3A%2F%2Flocalhost%3A43117%2Foauth2callback\r\n" +
  "Waiting for authentication (timeout 60s)...\r\n" +
  "Or, paste the authorization code here and press Enter: \x1b[?25h";
// Captured 2026-11-30, piped. Kilo's "enter code" is its polling token (a
// fake one of the same shape here); the code to confirm is the URL's.
const KILO =
  "\x1b[0m\n┌  Add credential\n│\n●  Go to: https://app.kilo.ai/device-auth?code=N84X-7ECJ\n│\n" +
  "●  Open https://app.kilo.ai/device-auth?code=N84X-7ECJ and enter code: " +
  "Xq9fZ2kLmP4vR7tY_wB3nC8dE1gH5jK6sA0uI2oQ4zT\n" +
  "\x1b[?25l│\n◒  Waiting for authorization\x1b[999D\x1b[J◐  Waiting for authorization";
const CLINE =
  "\x1b[2m[auth] Enter this code in your browser: GZWT-DSHS\x1b[0m\n" +
  "\x1b[2m[auth] https://authkit.cline.bot/device?user_code=GZWT-DSHS\x1b[0m\n";
// Kiro opens its portal and prints only a spinner.
const KIRO =
  "\x1b[?25l▰▱▱▱▱▱▱ Opening auth portal and logging in...▰▰▱▱▱▱▱ Opening auth portal and logging in...";

describe("parseLoginOutput", () => {
  it("reads the code from Kilo's device URL, not its polling token", () => {
    const o = parseLoginOutput(KILO);
    expect(o.url).toBe("https://app.kilo.ai/device-auth?code=N84X-7ECJ");
    expect(o.code).toBe("N84X-7ECJ");
    expect(o.asksForCode).toBe(false);
  });

  it("reads Cline's device code and URL", () => {
    const o = parseLoginOutput(CLINE);
    expect(o.url).toBe("https://authkit.cline.bot/device?user_code=GZWT-DSHS");
    expect(o.code).toBe("GZWT-DSHS");
  });

  it("finds nothing to show in Kiro's spinner", () => {
    expect(parseLoginOutput(KIRO)).toEqual({
      url: null,
      code: null,
      asksForCode: false,
      signedInAs: null,
    });
  });

  it("reads Claude Code's fallback URL and its paste-code prompt", () => {
    const o = parseLoginOutput(CLAUDE);
    expect(o.url).toBe(
      "https://claude.ai/oauth/authorize?z-Aj-lq2T2zvbx9Sr5Yug62AfUJGeIRuPfFlCDVBELBfE",
    );
    expect(o.asksForCode).toBe(true);
    expect(o.code).toBeNull();
  });

  it("skips Codex's localhost callback server and offers the auth URL", () => {
    const o = parseLoginOutput(CODEX);
    expect(o.url).toMatch(/^https:\/\/auth\.openai\.com\/oauth\/authorize\?/);
    expect(o.asksForCode).toBe(false);
  });

  it("reads Grok's device URL and code", () => {
    const o = parseLoginOutput(GROK);
    expect(o.url).toBe("https://accounts.x.ai/oauth2/device?user_code=VQSW-NV6S");
    expect(o.code).toBe("VQSW-NV6S");
  });

  it("reads Kimi's and Copilot's device codes", () => {
    expect(parseLoginOutput(KIMI).code).toBe("ABCD1234");
    expect(parseLoginOutput(KIMI).asksForCode).toBe(false);
    const c = parseLoginOutput(COPILOT);
    expect(c.url).toBe("https://github.com/login/device");
    expect(c.code).toBe("1234-5678");
  });

  it("strips terminal escape codes before matching", () => {
    const E = "\x1b";
    const o = parseLoginOutput(
      `${E}[?25lTo sign in, open this URL in your browser:${E}[4;1H  ` +
        `https://accounts.x.ai/oauth2/device?user_code=42EN-YCNG${E}[6;1H${E}[?25h` +
        `Confirm this code in your browser:${E}[8;1H  42EN-YCNG`,
    );
    expect(o.url).toBe("https://accounts.x.ai/oauth2/device?user_code=42EN-YCNG");
    expect(o.code).toBe("42EN-YCNG");
  });

  it("reads agy's sign-in page and its paste prompt, and no code from the URL", () => {
    const o = parseLoginOutput(AGY);
    expect(o.url).toMatch(/^https:\/\/accounts\.google\.com\/o\/oauth2\/auth\?/);
    expect(o.asksForCode).toBe(true);
    // "K9QF-2BQ7" inside the PKCE challenge is not a device code.
    expect(o.code).toBeNull();
  });

  it("reports who signed in when the CLI says so", () => {
    expect(parseLoginOutput("Signed in successfully as Octocat.").signedInAs).toBe("Octocat");
    expect(parseLoginOutput("").url).toBeNull();
  });
});

describe("lastOutputLine", () => {
  it("gives the CLI's last words, skipping prompts, notices and URLs", () => {
    expect(lastOutputLine("Opening browser…\nError: access denied by the user\n")).toBe(
      "Error: access denied by the user",
    );
    expect(lastOutputLine(AGY)).toBe("Authentication required. Please visit the URL to log in:");
    expect(lastOutputLine("")).toBeNull();
  });

  it("finds an error printed right after a prompt, on the prompt's line", () => {
    // Claude Code's stdout ends at its prompt; the error goes to stderr and
    // lands on the same line (captured 2026-11-29).
    const out =
      CLAUDE +
      "Couldn't log in: That code wasn't accepted. It may be incomplete, expired, already used, " +
      "or from an earlier sign-in attempt. Sign in again to get a new code.\n";
    expect(lastOutputLine(out)).toMatch(/^Couldn't log in: That code wasn't accepted\./);
  });

  it("shortens a long line", () => {
    const line = lastOutputLine(`Error: ${"x".repeat(300)}`)!;
    expect(line.length).toBe(158);
    expect(line.endsWith("…")).toBe(true);
  });
});
