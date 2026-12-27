#!/usr/bin/env node
// Holds the design tokens to the React UI's stylesheet while both exist
// (docs/native/adr/0009-design-and-motion-tokens.md).
//
//   node scripts/native/token-parity.mjs
//
// Fails when a token that names a CSS variable has another value than
// ui/src/globals.css gives that variable, in either theme, and when the UI uses
// a variable of the root that no token has. It reads the few CSS forms those
// variables are written in; one it doesn't know is an error, not a pass.

import fs from "node:fs";
import path from "node:path";

const repo = path.resolve(import.meta.dirname, "../..");
const read = file => fs.readFileSync(path.join(repo, file), "utf8");
const withoutComments = css => css.replace(/\/\*.*?\*\//gs, "");

/** The root element as the app dresses it in each theme (ui/src/stores/theme-store.ts). */
const ROOTS = {
  light: { root: true, classes: [], attrs: { "data-color-theme": "light" } },
  dark: { root: true, classes: ["dark"], attrs: { "data-color-theme": "zinc" } },
};

/** The root's variables that are no token, and why. */
const NOT_TOKENS = {
  "--selection-fg": "keeps the text's own colour",
  "--radius": "the steps of radius.json are what the UI draws",
  "--radius-sm": "a step of radius.json",
  "--radius-md": "a step of radius.json",
  "--sd-w": "the width of one screen's column",
};

// ── The cascade ──

/** The stylesheet's plain rules, in order: what is inside an at-rule is left out. */
function rulesOf(css) {
  const rules = [];
  let depth = 0, start = 0, open = 0;
  for (let i = 0; i < css.length; i++) {
    if (css[i] === ";" && depth === 0) start = i + 1;
    if (css[i] === "{" && depth++ === 0) open = i;
    if (css[i] === "}" && --depth === 0) {
      const selector = css.slice(start, open).trim();
      start = i + 1;
      if (selector.startsWith("@")) continue;
      const vars = [];
      for (const [, name, value] of css.slice(open + 1, i).matchAll(/(--[\w-]+)\s*:\s*([^;]+)/g)) vars.push([name, value.trim()]);
      if (vars.length) for (const one of selector.split(",")) rules.push({ selector: one.trim(), vars });
    }
  }
  return rules;
}

const PART = /:root|html|:not\(([^()]+)\)|\.([\w-]+)|\[([\w-]+)(?:="([^"]*)")?\]/g;

/** How specific `selector` is if it matches `el`, else null. One element's selector only. */
function matches(selector, el) {
  let weight = 0, length = 0;
  for (const m of selector.matchAll(PART)) {
    length += m[0].length;
    if (m[0] === ":root" || m[0] === "html") {
      if (!el.root) return null;
      weight += m[0] === "html" ? 1 : 100;
    } else if (m[1]) {
      if (matches(m[1], el) !== null) return null;
      weight += 100;
    } else {
      if (m[2] ? !el.classes.includes(m[2]) : !(m[3] in el.attrs) || (m[4] !== undefined && el.attrs[m[3]] !== m[4])) return null;
      weight += 100;
    }
  }
  return length === selector.length ? weight : null;
}

/** The variables the rules set on `el`, which is the root or somewhere under it. */
function setOn(rules, el, root) {
  const won = new Map();
  for (const { selector, vars } of rules) {
    const parts = selector.split(/\s+/);
    let weight = matches(parts.at(-1), el);
    if (weight === null || parts.length > 2) continue;
    if (parts.length === 2) {
      const above = root && matches(parts[0], root);
      if (typeof above !== "number") continue;
      weight += above;
    }
    for (const [name, value] of vars) if (weight >= (won.get(name)?.weight ?? 0)) won.set(name, { weight, value });
  }
  return new Map([...won].map(([name, { value }]) => [name, value]));
}

/** `text` with its `var()`s filled in. */
function fill(text, vars) {
  let out = text;
  for (let at; (at = out.lastIndexOf("var(")) >= 0;) {
    const end = closing(out, at + 3);
    const [name, ...fallback] = split(out.slice(at + 4, end));
    const value = vars.get(name.trim()) ?? (fallback.length ? fallback.join(",").trim() : null);
    if (value === null) throw new Error(`${name.trim()} isn't set`);
    out = out.slice(0, at) + value + out.slice(end + 1);
  }
  return out.trim();
}

function closing(text, open) {
  let depth = 0;
  for (let i = open; i < text.length; i++) {
    if (text[i] === "(") depth++;
    if (text[i] === ")" && --depth === 0) return i;
  }
  throw new Error(`unclosed: ${text}`);
}

/** `text` at the `separator`s outside parentheses. */
function split(text, separator = ",") {
  const parts = [""];
  let depth = 0;
  for (const c of text) {
    if (c === "(") depth++;
    if (c === ")") depth--;
    if (depth === 0 && c === separator) parts.push("");
    else parts[parts.length - 1] += c;
  }
  return parts.map(p => p.trim());
}

// ── Values, in the form both sides are compared in ──

/** Red, green and blue from 0 to 255, and alpha. */
function cssColor(text) {
  const inside = /^[\w-]+\((.*)\)$/s.exec(text)?.[1];
  let m;
  if (text === "transparent") return [0, 0, 0, 0];
  if ((m = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(text))) {
    const digits = m[1].length === 3 ? [...m[1]].map(d => d + d).join("") : m[1];
    return [0, 2, 4].map(i => parseInt(digits.slice(i, i + 2), 16)).concat(1);
  }
  if ((m = /^\d+, ?\d+, ?\d+$/.exec(text))) return text.split(",").map(Number).concat(1);
  if (/^rgba?\(/.test(text)) {
    const parts = split(inside).map(Number);
    if (parts.length >= 3 && parts.every(Number.isFinite)) return [...parts.slice(0, 3), parts[3] ?? 1];
  }
  if (/^color-mix\(in srgb,/.test(text)) {
    const [, first, second] = split(inside);
    const share = /^(.*\S)\s+([\d.]+)%$/s.exec(first);
    if (share && !second.endsWith("%")) {
      const a = cssColor(share[1]), b = cssColor(second), p = Number(share[2]) / 100;
      const alpha = a[3] * p + b[3] * (1 - p);
      return [0, 1, 2].map(i => (a[i] * a[3] * p + b[i] * b[3] * (1 - p)) / alpha).concat(alpha);
    }
  }
  throw new Error(`a colour written in a way this script doesn't read: ${text}`);
}

const sameColor = ([r, g, b, a]) => `#${[r, g, b].map(v => Math.round(v).toString(16).padStart(2, "0")).join("")} at ${+a.toFixed(4)}`;

function cssNumber(text) {
  const calc = /^calc\((.+?) \* ([\d.]+)\)$/.exec(text);
  if (calc) return cssNumber(calc[1]) * Number(calc[2]);
  const m = /^(-?[\d.]+)(px|%)?$/.exec(text);
  if (!m) throw new Error(`a number written in a way this script doesn't read: ${text}`);
  return Number(m[1]) / (m[2] === "%" ? 100 : 1);
}

/** A shadow list, as "x y blur spread colour" each. */
function cssShadow(text) {
  return split(text).map(one => {
    const parts = split(one, " ").filter(Boolean);
    const color = parts.find(p => /^(#|[a-z-]+\()/.test(p));
    const lengths = parts.filter(p => p !== "inset" && p !== color);
    while (lengths.length < 4) lengths.push("0");
    return `${lengths.map(cssNumber).join(" ")} ${sameColor(cssColor(color))}${parts.includes("inset") ? " inset" : ""}`;
  }).join(", ");
}

const tokenColor = v => sameColor([...v.hex.slice(1).match(/../g).map(h => parseInt(h, 16)), v.alpha ?? 1]);

/** For each type of token: its value, and a CSS value, in the same words. */
const TYPES = {
  color: [tokenColor, css => sameColor(cssColor(css))],
  dimension: [v => String(v.value), css => String(cssNumber(css))],
  number: [String, css => String(cssNumber(css))],
  fontFamily: [v => v.join(", "), css => split(css).map(name => name.replaceAll('"', "")).join(", ")],
  shadow: [
    v => v.map(s => `${[s.offsetX, s.offsetY, s.blur, s.spread].map(d => d.value).join(" ")} ${tokenColor(s.color)}${s.inset ? " inset" : ""}`).join(", "),
    cssShadow,
  ],
};

// ── The comparison ──

/** Every token of a group, with its path and type. */
function* tokensOf(group, at = [], type = undefined) {
  const own = group.$type ?? type;
  if ("$value" in group) yield { path: at, type: own, value: group.$value, css: group.$extensions?.["dev.fleetify"] };
  else for (const [name, child] of Object.entries(group)) if (!name.startsWith("$")) yield* tokensOf(child, [...at, name], own);
}

const rules = rulesOf(withoutComments(read("ui/src/globals.css")));
// Tailwind's `@theme` names the fonts, for the root.
const fonts = [...withoutComments(read("ui/src/globals.css")).matchAll(/(--font-(?:sans|mono))\s*:\s*([^;]+);/g)].map(m => [m[1], m[2]]);
const roots = Object.fromEntries(Object.entries(ROOTS).map(([theme, el]) => [theme, new Map([...fonts, ...setOn(rules, el, null)])]));

/** The element `selector` stands for, for a token whose variable isn't set on the root. */
function elementOf(selector) {
  const el = { root: false, classes: [], attrs: {} };
  for (const m of selector.matchAll(PART)) if (m[2]) el.classes.push(m[2]); else if (m[3]) el.attrs[m[3]] = m[4] ?? "";
  return el;
}

const wrong = [], known = new Set();
let compared = 0;
function compare(name, theme, type, value, css) {
  const vars = css.in ? new Map([...roots[theme], ...setOn(rules, elementOf(css.in), ROOTS[theme])]) : roots[theme];
  const [ofToken, ofCss] = TYPES[type];
  for (const variable of css.css) {
    if (!css.in) known.add(variable);
    compared++;
    try {
      const is = ofCss(fill(`var(${variable})`, vars)), has = ofToken(value);
      if (is !== has) wrong.push(`${name} (${theme}): the token is ${has}, ${variable} is ${is}`);
    } catch (error) {
      wrong.push(`${name} (${theme}): ${variable}: ${error.message}`);
    }
  }
}

for (const file of ["color", "shadow", "typography", "space", "radius", "motion"]) {
  const source = JSON.parse(read(`crates/fleetify-tokens/tokens/${file}.json`));
  if (source.light) {
    const dark = new Map([...tokensOf(source.dark, [], source.$type)].map(t => [t.path.join("."), t]));
    for (const t of tokensOf(source.light, [], source.$type)) {
      if (!t.css) continue;
      const name = `${file}.json ${t.path.join(".")}`;
      compare(name, "light", t.type, t.value, t.css);
      compare(name, "dark", t.type, dark.get(t.path.join(".")).value, t.css);
    }
  } else for (const t of tokensOf(source)) if (t.css) compare(`${file}.json ${t.path.join(".")}`, "light", t.type, t.value, t.css);
}

// A variable of the root that the UI draws with, and no token has.
const used = new Set();
for (const file of fs.readdirSync(path.join(repo, "ui/src"), { recursive: true })) {
  if (!/\.(css|tsx?)$/.test(file) || /__tests__|\.test\./.test(file)) continue;
  // Tailwind's `@theme` block only passes the variables on, to classes the UI doesn't use.
  const text = withoutComments(read(path.join("ui/src", file))).replace(/@theme inline \{[^}]*\}/, "");
  for (const [, name] of text.matchAll(/var\(\s*(--[\w-]+)/g)) used.add(name);
}
const missing = [...new Set([...roots.light.keys(), ...roots.dark.keys()])].filter(name => used.has(name) && !known.has(name) && !(name in NOT_TOKENS));
for (const name of missing) wrong.push(`${name}: the UI uses it, and no token has it`);

if (wrong.length) {
  console.error(wrong.join("\n"));
  console.error(`\n${wrong.length} of the design tokens differ from ui/src/globals.css. Change crates/fleetify-tokens/tokens, then run \`cargo run -p fleetify-tokens\`.`);
  process.exit(1);
}
console.log(`${compared} values agree with ui/src/globals.css.`);
