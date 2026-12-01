/**
 * The window loads no image from a third party on its own: not a favicon
 * service for the hosts the user browses or a model cites, and not a plugin
 * manifest's icon URL. Each request would tell that server what the user is
 * looking at. Plugin icons come from the backend already inlined as `data:`
 * URIs (`services/plugins/icons.rs`); `inlinePluginIcon` keeps the window from
 * loading anything else, and sites get a generic glyph.
 */
import { readdirSync, readFileSync } from "node:fs";
import { join, resolve, sep } from "node:path";
import { render } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { CitationCard } from "@/components/chat/citation-card";
import { inlinePluginIcon } from "@/lib/plugin-icon";

const SRC = resolve(__dirname, "../..");

/** The renderer sources, tests left out, as `src/`-relative paths. */
function sources(): { file: string; text: string }[] {
  return readdirSync(SRC, { recursive: true, encoding: "utf8" })
    .map((file) => file.split(sep).join("/"))
    .filter((file) => /\.tsx?$/.test(file))
    .filter((file) => !file.split("/").includes("__tests__") && !/\.test\.tsx?$/.test(file))
    .map((file) => ({ file, text: readFileSync(join(SRC, file), "utf8") }));
}

describe("third-party images", () => {
  it("no source uses a favicon service", { timeout: 30_000 }, () => {
    const offenders = sources()
      .filter(({ text }) => /s2\/favicons|favicons?\?domain=|icons\.duckduckgo\.com/.test(text))
      .map(({ file }) => file);
    expect(offenders).toEqual([]);
  });

  it("a citation shows no image from anywhere", () => {
    const { container } = render(
      <CitationCard
        block={{
          type: "citations",
          items: [{ url: "https://example.com/source", title: "The source", kind: "search_result" }],
        }}
      />,
    );
    expect(container.querySelector("img")).toBeNull();
  });

  it("a plugin icon is shown only as an inlined image", () => {
    const svg = "data:image/svg+xml;base64,PHN2Zy8+";
    const png = "data:image/png;base64,iVBORw0KGgo=";
    expect(inlinePluginIcon(svg)).toBe(svg);
    expect(inlinePluginIcon(png)).toBe(png);
    for (const other of [
      "https://api.iconify.design/mdi/github.svg",
      "http://169.254.169.254/latest/meta-data",
      "//evil.example/x.png",
      "data:text/html;base64,PHNjcmlwdD4=",
      " data:image/png;base64,iVBORw0KGgo=",
      "javascript:alert(1)",
      "",
      undefined,
      null,
    ]) {
      expect(inlinePluginIcon(other), String(other)).toBeUndefined();
    }
  });
});
