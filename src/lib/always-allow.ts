import type { PermissionRequest } from "@/stores/chat-store";

/**
 * Whether a permission card offers "Always allow" for `request`. The backend
 * decides and says so in `can_always_allow` (`subject` and `can_always_allow`
 * in `crates/fleetify-backend/src/bridges/permission.rs`): only when it read a
 * precise key from the call (one "Always allow" covers the tool plus this
 * exact command, path or raw input), and never for the browser's `eval`. The
 * renderer follows it rather than judging the name. A request that doesn't
 * say keeps the button.
 */
export function canAlwaysAllow(request: Pick<PermissionRequest, "can_always_allow">): boolean {
  return request.can_always_allow !== false;
}
