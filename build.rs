//! Windows gives a program's main thread 1 MB of stack; building the CLI's whole clap tree (every command
//! and flag) needs more, so `shotseer` overflowed on start. 16 MB, as the main thread has on macOS
//! (8 MB) and Linux (8 MB) with room to spare. The main thread itself must stay: the Mac's USB tether runs
//! its event loop there, so the CLI can't move to a spawned thread instead.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let stack = 16 * 1024 * 1024;
        match std::env::var("CARGO_CFG_TARGET_ENV").as_deref() {
            Ok("msvc") => println!("cargo:rustc-link-arg-bins=/STACK:{stack}"),
            _ => println!("cargo:rustc-link-arg-bins=-Wl,--stack,{stack}"),
        }
    }
}
