//! Fuzz target: `shotseer::fuzz::media` (see src/fuzz.rs). `cargo xtask fuzz media [secs]`.
#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| shotseer::fuzz::media(data));
