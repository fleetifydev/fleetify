//! Faithful subset of `app/services/provider_inspector.py`: Claude skills
//! scanner over `~/.claude/skills/<name>/SKILL.md` (+ project-local
//! `<project>/.claude/skills/`). Codex skills + hooks + commands
//! land as follow-up Phase 2/3 increments. Frontmatter parsing is the
//! minimal subset (name, description) sufficient for the renderer's
//! Skills tab; full YAML support is not required.

use std::path::{Path, PathBuf};

use serde::Serialize;

mod commands;
mod hooks;
mod skills;

pub use commands::*;
pub use hooks::*;
pub use skills::*;

#[cfg(test)]
mod tests;
