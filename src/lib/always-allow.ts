import type { PermissionRequest } from "@/stores/chat-store";

/**
 * Whether a permission card offers "Always allow" for `request`. The backend
 * decides from the call itself and says so in `can_always_allow`
 * (`can_always_allow` in `crates/fleetify-backend/src/bridges/permission.rs`):
 * never for the browser's `eval`, nor for a name that is only a tool kind or
 * a protocol method. The renderer follows it rather than judging the name.
 * A request that doesn't say (the agentic loop's) keeps the button.
 */
export function canAlwaysAllow(request: Pick<PermissionRequest, "can_always_allow">): boolean {
  return request.can_always_allow !== false;
}
