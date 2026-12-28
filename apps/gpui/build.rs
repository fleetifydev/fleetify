//! Puts the app's icon into the Windows program.

fn main() {
    println!("cargo:rerun-if-changed=packaging/windows/app.rc");
    println!("cargo:rerun-if-changed=../../src-tauri/icons/icon.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        embed_resource::compile("packaging/windows/app.rc", embed_resource::NONE)
            .manifest_optional()
            .expect("couldn't put the icon into the program");
    }
}
