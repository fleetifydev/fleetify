/**
 * Text an agent controls (a session title, a folder name) goes into the
 * Staff Agent's prompt, and the backend reads directives such as
 * `[[DISPATCH:…]]` out of what the Staff Agent writes. So such text goes in
 * with its double brackets turned into lookalikes (⟦ ⟧): nothing in it parses
 * as a directive, even if the Staff Agent repeats it word for word. Mirrors
 * `neutralize_directives` in `crates/fleetify-backend/src/services/dispatch.rs`.
 */
export function neutralizeDirectives(text: string): string {
  return text.replace(/\[\[/g, "⟦").replace(/\]\]/g, "⟧");
}
