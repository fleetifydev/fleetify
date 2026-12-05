//! What users add to their agents: plugins from a marketplace, their own
//! library of prompts, skills, commands and hooks, the personas a session
//! can take ([`templates`]), and the slash commands all of it offers
//! ([`command_catalog`]).

pub mod command_catalog;
pub mod library;
pub mod plugins;
pub mod templates;
