// The browser the renderer's modules expect, as far as they use it at rest:
// storage that keeps nothing, no network and no app behind it. A module is
// loaded after `installBrowser`.

/** Enough of `window` for the stores and the WebSocket client to load. */
export function installBrowser() {
  const storage = () => {
    const items = new Map();
    return {
      getItem: k => items.get(k) ?? null,
      setItem: (k, v) => void items.set(k, String(v)),
      removeItem: k => void items.delete(k),
      clear: () => items.clear(),
      key: i => [...items.keys()][i] ?? null,
      get length() { return items.size; },
    };
  };
  const target = new EventTarget();
  const element = () => ({ style: {}, dataset: {}, classList: { add() {}, remove() {}, toggle() {}, contains: () => false }, setAttribute() {}, appendChild() {}, append() {}, remove() {}, addEventListener() {}, removeEventListener() {} });
  const window = globalThis;
  const define = (name, value) => Object.defineProperty(window, name, { value, configurable: true, writable: true });
  define("window", window);
  define("localStorage", storage());
  define("sessionStorage", storage());
  define("location", new URL("tauri://localhost/"));
  define("document", Object.assign(new EventTarget(), {
    documentElement: element(), body: element(), head: element(), compatMode: "CSS1Compat", visibilityState: "visible", hidden: false, hasFocus: () => true,
    createElement: element, getElementById: () => null, querySelector: () => null, querySelectorAll: () => [],
  }));
  define("matchMedia", () => Object.assign(new EventTarget(), { matches: false, addListener() {}, removeListener() {} }));
  define("addEventListener", target.addEventListener.bind(target));
  define("removeEventListener", target.removeEventListener.bind(target));
  define("dispatchEvent", target.dispatchEvent.bind(target));
  define("fetch", async () => { throw new TypeError("no network"); });
}
