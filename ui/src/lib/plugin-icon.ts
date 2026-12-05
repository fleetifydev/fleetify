/**
 * A plugin manifest's `icon`, if the window may show it: an image the backend
 * already inlined as a `data:` URI (`services/plugins/icons.rs`). A URL is
 * never shown, so the window never fetches an icon from the manifest's
 * server itself, which would tell that server who looks at the plugin.
 */
export function inlinePluginIcon(icon: string | null | undefined): string | undefined {
  return typeof icon === "string" && icon.startsWith("data:image/") ? icon : undefined;
}
