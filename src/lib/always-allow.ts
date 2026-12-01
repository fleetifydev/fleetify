import type { PermissionRequest } from "@/stores/chat-store";

/**
 * Whether a permission card offers "Always allow" for `request`. The backend
 * decides and says so in `can_always_allow` (`subject` and `can_always_allow`
 * in `crates/fleetify-backend/src/bridges/permission.rs`): never for the
 * browser's `eval`, for a name that is only a tool kind or a protocol method,
 * or for a prompt with nothing narrow enough to scope one "Always allow" to,
 * which covers the tool plus this exact command or path. The renderer
 * follows it rather than judging the name. A request that doesn't say keeps
 * the button.
 */
export function canAlwaysAllow(request: Pick<PermissionRequest, "can_always_allow">): boolean {
  return request.can_always_allow !== false;
}
