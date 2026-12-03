// sqlx::migrate! embeds migrations/ at compile time, and a new .sql file alone
// doesn't make Cargo rebuild the crate.
fn main() {
    println!("cargo:rerun-if-changed=migrations");
}
