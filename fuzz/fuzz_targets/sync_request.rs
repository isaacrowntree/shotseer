//! Fuzz target: `shotseer::fuzz::sync_request` (see src/fuzz.rs). `cargo xtask fuzz sync_request [secs]`.
#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| shotseer::fuzz::sync_request(data));
