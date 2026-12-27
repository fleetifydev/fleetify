// Markdown as the chat shows it: what `MarkdownBody` renders, read back from
// its HTML. The Rust side has the same tree without the HTML.

import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { fromHtml } from "hast-util-from-html";
import { seeded } from "./renderer.mjs";

export const crate = "fleetify-content";

const PAGE = "tauri://localhost/";
const BLOCKS = new Set(["p", "h1", "h2", "h3", "h4", "h5", "h6", "blockquote", "ul", "ol", "li", "pre", "hr", "table", "div", "thead", "tbody", "tr", "th", "td"]);
const GREEN = "rgb(64,180,120)";

export async function record(renderer) {
  const { MarkdownBody } = await renderer.load("components/chat/message/markdown-body.tsx");
  const directives = await renderer.load("components/chat/message/directive-text.ts");
  const { neutralizeDirectives } = await renderer.load("lib/directives.ts");
  const { linkTarget } = await renderer.load("lib/links.ts");
  const { imageSource } = await renderer.load("components/marketplace/detail/markdown-image.tsx");
  const show = text => tree(renderToStaticMarkup(createElement(MarkdownBody, { text })), linkTarget);
  return {
    markdown: passages().map(text => ({ text, is: show(text) })),
    directives: directiveCases(directives, neutralizeDirectives),
    images: images().flatMap(url => ["ask", "allowlist"].map(policy => ({ url, policy, is: imageSource(url, policy) }))),
  };
}

// ── what is on screen, from the HTML ────────────────────────────────────────

const tag = node => (node?.type === "element" ? node.tagName : null);
const raw = node => (node.type === "text" ? node.value : (node.children ?? []).map(raw).join(""));
const style = node => String(node.properties?.style ?? "").replaceAll(" ", "");

function tree(html, linkTarget) {
  const body = fromHtml(html, { fragment: true }).children[0];
  // where a space shows on the line: CSS's `white-space: normal`
  let line = "start", space = null;
  const endLine = () => {
    if (line === "space") space[1] = space[1].slice(0, -1);
    line = "start";
  };
  const text = value => {
    const out = ["text", ""];
    for (const c of value) {
      if (!/[ \t\n\r]/.test(c)) { out[1] += c; line = "text"; }
      else if (line === "text") { out[1] += " "; line = "space"; space = out; }
    }
    return out;
  };
  const all = nodes => nodes.flatMap(n => (n.type === "text" ? [text(n.value)] : tag(n) === "section" ? all(n.children) : tag(n) ? [one(n)].filter(Boolean) : []));
  const block = (head, children) => {
    endLine();
    const out = [...head, ...all(children)];
    endLine();
    return out;
  };
  const inline = out => { line = "text"; return out; };
  const kids = (node, name) => node.children.filter(c => tag(c) === name);

  function code(pre) {
    endLine();
    const card = kids(pre, "div")[0];
    // An empty block with no language shows as empty inline code.
    if (!card) return ["code-block", "", raw(pre), false];
    const [head, body] = card.children;
    if (tag(body) === "pre") {
      const label = raw(kids(head, "span")[0]);
      return ["code-block", label === "code" ? "" : label, raw(body), false];
    }
    const lines = body.children.map(l => l.children.flatMap(s => (s.type === "text" ? [[s.value, "text"]] : [[raw(s), style(s).includes(GREEN) ? "connector" : style(s).includes("--c-high") ? "state" : "text"]])).filter(([t]) => t));
    return ["diagram", lines];
  }

  function one(node) {
    const { tagName: name, properties: p, children } = node;
    const cls = [].concat(p.className ?? []);
    if (cls.includes("katex-display") || cls.includes("katex")) {
      const block = cls.includes("katex-display");
      const find = n => (tag(n) === "annotation" ? raw(n) : (n.children ?? []).map(find).find(x => x != null));
      const out = ["math", block, block ? find(node).trimEnd() : find(node)];
      if (block) endLine(); else line = "text";
      return out;
    }
    // TeX that KaTeX can't read: it shows the source.
    if (cls.includes("katex-error")) return inline(["math", false, raw(node)]);
    switch (name) {
      case "p": case "blockquote": return block([name], children);
      case "h1": case "h2": case "h3": case "h4": case "h5": case "h6": return block([name], children);
      case "ul": return block(["ul"], children);
      case "ol": return block(["ol"], children);
      case "li": {
        const box = [node, ...kids(node, "p")].map(n => [n, kids(n, "input")[0]]).find(([, b]) => b);
        if (!box) return block(["li", null], children);
        const [holder, input] = box;
        holder.children.splice(holder.children.indexOf(input), 1);
        const rest = children.filter(c => !(c === holder && !holder.children.length));
        return block(["li", !!input.properties.checked], rest);
      }
      case "pre": return code(node);
      case "hr": endLine(); return ["hr"];
      case "div": return all(children)[0];
      case "table": {
        const rows = [...kids(node, "thead"), ...kids(node, "tbody")].flatMap(g => kids(g, "tr").map(r => [tag(g) === "thead", r]));
        return ["table", ...rows.map(([header, r]) => ["row", header, ...r.children.filter(c => tag(c)).map(c => block(["cell"], c.children))])];
      }
      case "br": { endLine(); return ["br"]; }
      case "strong": case "em": case "del": case "sup": return [name, ...all(children)];
      case "code": {
        const out = text(raw(node));
        out[0] = "code";
        if (!out[1]) line = "text";
        return out;
      }
      case "a": {
        const opens = /^Open (.*?)(?::(\d+)(?::(\d+))?)?$/.exec(p.title ?? "");
        // Each text's footnotes have a name of its own in front, which React makes
        // up. The native apps tell them apart by the text they stand in.
        const note = id => id.replace(/^_R_\w*_-(fn|fnref)-/, "user-content-$1-");
        const to = opens && !p.rel ? ["file", opens[1], opens[2] ? +opens[2] : null, opens[3] ? +opens[3] : null]
          : (t => [t.kind, ...(t.kind === "external" ? [t.url] : t.kind === "anchor" ? [note(t.id)] : [])])(linkTarget(p.href, PAGE));
        return ["a", to, ...all(children)];
      }
      case "button": return inline(["img", "ask", raw(node).replace(/^Load image from /, ""), p.title ?? ""]);
      case "img": return inline(["img", "load", p.src, p.alt ?? ""]);
      case "span": return inline(["img", "alt", raw(node)]);
      default: throw new Error(`<${name}> is not known here`);
    }
  }
  const prune = n => (Array.isArray(n) ? n.filter(c => !(Array.isArray(c) && c[0] === "text" && c[1] === "")).map(prune) : n);
  const out = all(body.children);
  endLine();
  return prune(out);
}

// ── what is tried ───────────────────────────────────────────────────────────

const PIECES = [
  "# One\n", "## Two *x*\n", "### Three ###\n", "#### Four", "###### Six", "Setext\n===", "Setext `two`\n---", "#not a heading",
  "Plain text over\ntwo lines.", "Hard  \nbreak and\\\nanother.", "   indented a little", "Trailing spaces   ", "Tabs\tinside",
  "**bold** and *em* and ***both*** and ~~gone~~ and ~one~", "a**b**c and snake_case_name and __init__", "**bold **not", "2 * 3 * 4 = 24",
  "`code` and `` a`b `` and ` `", "`unclosed code", "an `inline\ncode` over lines",
  "- a\n- b\n- c", "- a\n\n- b", "* a\n  * b\n    * c\n* d", "1. one\n2. two", "3. three\n4. four", "1) one\n2) two", "- a\n\n  more\n- b", "- a\n  ```js\n  x\n  ```\n- b",
  "- [ ] todo\n- [x] done\n- [X] **also**", "- [ ] todo\n\n- [x] done", "- [ ]\n- [x]", "- item\n  continued", "- # head in item", "-\n- empty first", "10. ten\n   - nested", "+ plus",
  "> quote", "> quote\n> more\n\nafter", "> - a\n> - b", "> nested\n>> deeper", "lazy > not a quote", "> lazy\ncontinuation",
  "```ts\nconst x = 1;\n```", "```\nplain\n```", "```\n```", "```rust,ignore\nfn x() {}\n```", "```js title=\"a b\"\nx\n```", "~~~\ntilde\n~~~", "    indented code\n    more", "```python\nunclosed", "````md\n```\ninner\n```\n````", "```\ntrailing blank\n\n```", "```math\nx^2\n```",
  "```\nA → B → DONE\n```", "```text\n┌───┐\n│ OK │ READY\n└───┘\n```", "```diagram\nSTART ──▶ İŞLEM ──▶ END\n\nx\n```", "```\none → arrow\n```", "```sh\na → b → c\n```", "```\nABC→DEF GHİJ aBCD ABC1 ABC_D ─ ─\n```",
  "| a | b |\n|---|---|\n| 1 | 2 |", "| a | b |\n|:--|--:|\n| 1 |\n| 1 | 2 | 3 |", "a | b\n:-:|---\n`x|y` | **z**", "| a |\n|---|\n\nafter", "| a \\| b | c |\n|--|--|\n| `d \\| e` | f |", "|a|\n|b|", "| only | head |\n|---|---|",
  "[site](https://example.com)", "[with title](https://example.com/a?b=c#d \"The title\")", "<https://example.com/x>", "https://example.com/path_(x)?q=1.", "www.example.com and more", "me@example.com", "[mail](mailto:me@example.com)",
  "[file](src/main.rs)", "[line](src/main.rs:41)", "[col](./src/a/b.tsx:41:5)", "[hash](docs/a.md#L12)", "[hash word](docs/a.md#usage)", "[abs](/home/me/x.py:3)", "[space](<src/my file.ts>)", "[enc](src/my%20file.ts:9)", "[tr](src/çark.ts)", "[drive](C:/work/app.ts:7)", "[query](a/b.json?x=1)", "[dir](src/components)", "[noext](Makefile)", "[dot](.env)", "[js](javascript:alert(1))", "[data](data:text/html,x)", "[anchor](#usage)", "[anchor enc](#a%20b)", "[rel](/some/page)", "[proto](//example.com/x)", "[empty]()", "[ftp](ftp://x.y/z)", "[irc](irc://x/y)", "[caps](HTTPS://EXAMPLE.com/Ü ü)", "[caps](<HTTPS://EXAMPLE.com/Ü ü>)", "[port](http://localhost:3000)", "[bad](https://exa mple.com)", "[bad host](https://a b/)", "[idn](https://örnek.com/)",
  "[ref]\n\n[ref]: https://example.com/ref \"T\"", "[text][Ref] and [Ref][]\n\n[ref]: <src/x.rs:2>", "[missing] and [missing][x]", "[a]: https://one.example\n[a]: https://two.example\n\n[a]",
  "![alt](https://example.com/x.png)", "![alt text](https://img.shields.io/x.svg \"t\")", "![d](data:image/png;base64,AAAA)", "![h](http://example.com/x.png)", "![](rel.png)", "![rel](rel.png)", "![](https://example.com:8443/x.png)", "[![b](https://a.example/b.png)](https://example.com)", "![r][pic]\n\n[pic]: https://p.example/i.png",
  "<b>html</b> inline <!-- c -->", "<div>\nblock\n</div>", "<details>\n<summary>x</summary>\n\ntext\n\n</details>", "a<br>b", "&amp; &copy; &#35; &nope;", "\\*not em\\* \\# \\[x\\]",
  "---", "***", "a\n\n\n\nb", "Inline $x^2$ math", "Costs $5 and $6 today", "$$\n\\frac{a}{b}\n$$", "$$x$$ inline", "\\$5", "a $ b $ c",
  "Note[^1] and again[^1] and [^b].\n\n[^1]: First *note*.\n[^b]: Second\n\n    with more", "Missing[^zz]", "Code note[^c]\n\n[^c]:\n    ```\n    x\n    ```",
  "emoji 🚀 and ünïcode", "a * b\n* c", "“quotes” — dash…", "line one  \n  line two", "**a** **b**", " *a* ", "x ` ` y", "a [ ](https://example.com) b", "tail **bold** ", "[[STOP:abc-1]] gone", "see [[SPAWN:{\"a\":", "http://a.example,http://b.example", "(https://example.com/a_b_c)", "**https://example.com**", "x@y", "1. a\n1. b\n\n   c", "- a\n- b\n\n\n- c", "* a\n+ b",
];

function passages() {
  const random = seeded(3);
  const mixed = Array.from({ length: 160 }, () =>
    Array.from({ length: random.int(2, 6) }, () => random.pick(PIECES)).join(random.pick(["\n\n", "\n\n", "\n"])));
  return [...PIECES, ...mixed];
}

function images() {
  return ["", "https://example.com/a.png", "https://github.com/a/b.png", "https://github.com:444/a.png", "https://u:p@github.com/a.png", "https://GITHUB.com/x", "http://github.com/a.png", "data:image/svg+xml,x", "DATA:IMAGE/png;base64,A", "data:text/html,x", "a.png", "/a.png", "//x.y/z.png", "https://img.shields.io/badge/a-b", "ftp://x/y.png", "https://örnek.com/ü.png", "https://example.com:443/x"];
}

function directiveCases(d, neutralizeDirectives) {
  const texts = [
    "", "plain", "a\n\n\n\nb", "[[DISPATCH:abc-12|do it]] rest", "x [[DISPATCH:not hex|y]] z", "[[dispatch:ABC|lower]]", "[[DIRECT_DISPATCH:ab|x]]", "[[READ_AGENT:ab|3]] a", "[[STOP:ab]][[RESTART:cd]]",
    "[[SPAWN:{\"n\":1,\n\"b\":[1]}]] then [[SPAWN:{\"x\"", "[[SPAWN:a]] [[SPAWN:b]]", "[[ASK]]{\"q\":1}[[/ASK]] tail", "[[ASK]]{\"q\"", "[[REMEMBER_USER:likes\ntea]]ok", "[[REMEMBER_USER:lik",
    "going [", "going [[", "going [[D", "going [[DISP", "going [[DISPATCH:ab", "going [[ST", "going [[stop:ab", "going [[link", "going [[link:x", "done [[x]] [", "a [[b]] c [[ASK", "[[AS", "text [[SPAWN",
    "hi\n\n---\n[FLEET STATUS - 3 agents]\na\n[END STATUS]", "hi [FLEET STATUS]x[END STATUS]  \nmore", "[AGENT CONTEXT: a]\nx\n[END CONTEXT]\n\nhello", "[RECALL CONTEXT]x[END RECALL CONTEXT]\nq",
    "[AUTO MODE] do", "[auto mode]\n\ndo", "[Auto-planner routed 2 task(s): a, b]\n\ngo", "[Auto-planner routed 1 task(s): a] [AUTO MODE] go", "[fleet:compaction] /compact", "[fleet:Enhance-Prompt] x", "[fleet:auto-intro]", "[fleet:other] x", "  padded  ",
    "a [[b]] ]] [[[c]]]",
  ];
  return texts.map(text => ({
    text,
    is: {
      user: d.cleanUserText(text), reply: d.stripInternalTokens(text), streaming: d.stripStreamingTokens(text),
      spawns: d.countSpawnTokens(text), neutral: neutralizeDirectives(text),
    },
  }));
}
