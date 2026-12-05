//! File helpers the services share: replacing a file in one step
//! ([`atomic_file`]) and copying a folder.

use std::path::{Path, PathBuf};

pub mod atomic_file;

/// The user's home folder: `USERPROFILE`, else `HOME`. `None` when neither
/// is set, for the callers that skip what lives there rather than fall back
/// to the working folder as `fleetify_core::user_home` does.
pub fn home_dir() -> Option<PathBuf> {
    std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .ok()
        .map(PathBuf::from)
}

/// Copy a folder tree. A symlink is refused, never followed: copying it
/// would copy whatever it points at.
pub fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("refusing to copy the symlink {}", from.display()),
            ));
        } else if kind.is_dir() {
            copy_dir_recursive(&from, &to)?;
        } else {
            std::fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
