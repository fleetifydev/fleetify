//! Puts the app's icon into the Windows program, and tells the Linux one where
//! the libraries are that its packages bring.

fn main() {
    println!("cargo:rerun-if-changed=packaging/windows/app.rc");
    println!("cargo:rerun-if-changed=../../src-tauri/icons/icon.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        embed_resource::compile("packaging/windows/app.rc", embed_resource::NONE)
            .manifest_optional()
            .expect("couldn't put the icon into the program");
    }
    // scripts/native/package.mjs puts them there. As an RPATH, the older of the two
    // kinds, since the newer one doesn't count for what these libraries load.
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "linux") {
        println!("cargo:rustc-link-arg-bins=-Wl,--disable-new-dtags,-rpath,$ORIGIN/lib");
    }
}
