//! Gives the player on Windows as much stack as it has on the other systems.
//! A page with containers in containers needs it, and Windows gives only 1 MB.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|env| env == "msvc") {
        println!("cargo::rustc-link-arg-bins=/STACK:8388608");
    }
}
