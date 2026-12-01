import { describe, expect, it } from "vitest";
import { cleanQuery, gist, inWords, modelName, plain } from "../fleet-text";

describe("fleet text", () => {
  it("takes markdown marks out of a line", () => {
    expect(plain("Working in **cryonicx** with `the default model` · [docs](http://x)")).toBe("Working in cryonicx with the default model · docs");
    expect(plain("## Done\n- one")).toBe("Done\none");
  });

  it("says model ids the way people say them", () => {
    expect(modelName("claude-sonnet-5-5")).toBe("Sonnet 5.5");
    expect(modelName("claude-opus-5")).toBe("Opus 5");
    expect(modelName("gpt-5.3-codex")).toBe("GPT-5.3 Codex");
    expect(modelName(null)).toBe("");
  });

  it("gives a reply's gist for one line: its last paragraph of prose, without tables or code", () => {
    const reply = "Şu an 7 agent var:\n\n| Agent | Proje |\n|---|---|\n| ios | ~/ios |\n\nSon hareket **akamei** projesindeydi.\nSonra durdu.\n\nBirine iş vermek ister misin?";
    expect(gist(reply)).toEqual({ text: "Birine iş vermek ister misin?", more: true });
    expect(gist("Tamam, `ios` oturumunu başlattım.")).toEqual({ text: "Tamam, ios oturumunu başlattım.", more: false });
    expect(gist("Bak:\n\n```ts\nconst a = 1;\n\nconst b = 2;\n```")).toEqual({ text: "Bak:", more: true });
    expect(gist("| a |\n|---|")).toEqual({ text: "", more: true });
  });
});

describe("inWords", () => {
  const sh = (command: string) => inWords({ name: "Bash", input: { command } });
  it("says what a shell command is for, never the command line", () => {
    expect(sh("grep -rn -i 'android' akamei/profiles")).toBe("Searching the code");
    expect(sh("cd /Users/me/app && pnpm test")).toBe("Running tests");
    expect(sh("cargo clippy --workspace -- -D warnings")).toBe("Checking the code");
    expect(sh("pnpm add currency.js")).toBe("Installing packages");
    expect(sh("git push -u origin feat/x")).toBe("Committing and pushing");
    expect(sh("ls -la src")).toBe("Looking through files");
    expect(sh("./scripts/odd.sh --flag")).toBe("Running a command");
  });
  it("names the file a file tool works on", () => {
    expect(inWords({ name: "Edit", input: { file_path: "/a/b/src/auth.ts" } })).toBe("Editing auth.ts");
    expect(inWords({ name: "Read", input: { file_path: "/a/README.md" } })).toBe("Reading README.md");
    expect(inWords({ name: "Grep", input: { pattern: "foo" } })).toBe("Searching the code");
  });
});

describe("cleanQuery", () => {
  it("drops control characters a shortcut slips into a field, keeps the text", () => {
    expect(cleanQuery("\u000b")).toBe("");
    expect(cleanQuery("typed\u000b errors\u0000")).toBe("typed errors");
    expect(cleanQuery("rss feed · 2/5")).toBe("rss feed · 2/5");
  });
});
