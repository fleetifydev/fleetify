import type { AuthUser } from "@/lib/api";

/**
 * The last signed-in user as App stored it in `fleet:user`, or null when
 * nothing usable is there. Launch falls back to it when the shell could not
 * reach the sign-in server (offline, server down): the saved sign-in is
 * still good, so the user carries on instead of being sent to sign in.
 */
export function readCachedUser(raw: string | null): AuthUser | null {
  if (!raw) return null;
  try {
    const u = JSON.parse(raw) as Partial<AuthUser> | null;
    if (!u || typeof u.id !== "string" || u.id === "") return null;
    return {
      id: u.id,
      name: typeof u.name === "string" ? u.name : "",
      email: typeof u.email === "string" ? u.email : "",
    };
  } catch {
    return null;
  }
}
