/**
 * The renderer's REST and WebSocket client for the backend, one module per
 * topic under ./api/. Callers (and tests that mock it) import everything
 * from "@/lib/api"; this file only re-exports.
 */
export { apiFetch, backendFetch, clearToken, type AuthUser } from "./api/client";
export * from "./api/preload";
export * from "./api/ssh";
export * from "./api/catalog";
export * from "./api/docker";
export * from "./api/scan";
export * from "./api/sessions";
export * from "./api/session-info";
export * from "./api/memory";
export * from "./api/repos";
export * from "./api/account";
export * from "./api/history";
export * from "./api/enhance";
export * from "./api/fleet";
export * from "./api/routing";
export * from "./api/sockets";
