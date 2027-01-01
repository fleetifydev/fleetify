//! serde + sqlx::FromRow structs. Field names are the original snake_case
//! names — the clients of the wire protocol depend on these exact names.

pub mod account;
pub mod memory;
pub mod message;
pub mod session;
pub mod user;
pub mod user_memory;
