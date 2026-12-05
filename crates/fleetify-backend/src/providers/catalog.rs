//! `'static` provider catalog — single source of truth for the renderer's
//! Settings tiles, the chat composer's model picker, and the chat-dispatch
//! site in `routers/chat.rs`.
//!
//! Schema is shaped by what the renderer needs to render a tile (display
//! name, kind, default models, auth flavor) plus what the backend needs to
//! dispatch (default base URL, env-var hint for legacy migration). Anything
//! provider-specific that doesn't fit (Perplexity citations, NVIDIA NIM
//! provider-prefixed model ids, Ollama dynamic models) lives in
//! `ProviderExtras` so the renderer can branch on capability flags without
//! hard-coding provider ids.

mod context;
mod entries;
mod indicators;
mod models;
mod types;

pub use context::{context_window_tokens, parse_context_window};
pub use entries::CATALOG;
pub use types::{
    AuthIndicator, AuthSpec, InstallHints, ModelSpec, ProviderExtras, ProviderKind, ProviderSpec,
};

#[cfg(test)]
mod tests;
