//! Writes the design tokens as Rust and as Swift.
//!
//!   cargo run -p fleetify-tokens              write both files
//!   cargo run -p fleetify-tokens -- --check   fail if they are out of date

mod generator;

use std::path::Path;

use anyhow::{bail, Context, Result};

const REPOSITORY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let check = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => false,
        ["--check"] => true,
        _ => bail!("usage: cargo run -p fleetify-tokens [-- --check]"),
    };

    let repository = Path::new(REPOSITORY);
    let tokens = generator::read(&repository.join("crates/fleetify-tokens/tokens"))?;
    let outputs = [
        (
            "crates/fleetify-tokens/src/generated.rs",
            generator::rust(&tokens),
        ),
        (
            "apps/macos/Fleetify/Generated/DesignTokens.swift",
            generator::swift(&tokens)?,
        ),
    ];

    let mut stale = Vec::new();
    for (name, text) in outputs {
        let path = repository.join(name);
        if check {
            // A checkout on Windows may have CRLF line ends.
            let had = std::fs::read_to_string(&path).unwrap_or_default();
            if had.replace("\r\n", "\n") != text {
                stale.push(name);
            }
            continue;
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .with_context(|| format!("can't create {}", dir.display()))?;
        }
        std::fs::write(&path, text).with_context(|| format!("can't write {}", path.display()))?;
        println!("wrote {name}");
    }
    if !stale.is_empty() {
        bail!(
            "out of date: {}\nrun `cargo run -p fleetify-tokens` and commit what it writes",
            stale.join(", ")
        );
    }
    Ok(())
}
