//! Shared by the performance examples (`bench`, `ingest`, `cullbench`, `searchbench`):
//! percentiles, process memory, and the `--json <file>` output `cargo xtask perf` reads.
#![allow(dead_code)]
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]

use std::path::PathBuf;

/// p50 / p95 / mean / min / max of a set of samples (any unit).
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct Stats {
    pub n: usize,
    pub p50: f64,
    pub p95: f64,
    pub mean: f64,
    pub min: f64,
    pub max: f64,
}

pub fn stats(xs: &[f64]) -> Stats {
    let mut s = xs.to_vec();
    s.sort_by(f64::total_cmp);
    let at = |p: f64| if s.is_empty() { 0.0 } else { s[((p * s.len() as f64) as usize).min(s.len() - 1)] };
    Stats {
        n: s.len(),
        p50: at(0.5),
        p95: at(0.95),
        mean: if s.is_empty() { 0.0 } else { s.iter().sum::<f64>() / s.len() as f64 },
        min: s.first().copied().unwrap_or(0.0),
        max: s.last().copied().unwrap_or(0.0),
    }
}

/// Peak resident memory of this process so far, MB.
pub fn peak_rss_mb() -> f64 {
    #[cfg(unix)]
    {
        // SAFETY: rusage is plain integers: all-zero is a valid value.
        let mut ru: libc_rusage::Rusage = unsafe { std::mem::zeroed() };
        // SAFETY: `ru` is a valid, writable rusage for the call (0 = RUSAGE_SELF).
        unsafe { libc_rusage::getrusage(0, &mut ru) };
        // macOS reports bytes, Linux kilobytes.
        if cfg!(target_os = "macos") { ru.ru_maxrss as f64 / 1e6 } else { ru.ru_maxrss as f64 * 1024.0 / 1e6 }
    }
    #[cfg(windows)]
    {
        win::memory().1
    }
}

/// Memory this process uses now, MB (macOS: physical footprint, as Activity Monitor shows; Windows: working set).
pub fn rss_mb() -> f64 {
    #[cfg(target_os = "macos")]
    {
        mac::footprint(std::process::id() as i32).unwrap_or(0.0)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::fs::read_to_string("/proc/self/statm")
            .ok()
            .and_then(|s| s.split_whitespace().nth(1)?.parse::<f64>().ok())
            .map_or(0.0, |pages| pages * 4096.0 / 1e6)
    }
    #[cfg(windows)]
    {
        win::memory().0
    }
}

#[cfg(unix)]
mod libc_rusage {
    #[repr(C)]
    pub struct Timeval {
        pub tv_sec: i64,
        pub tv_usec: i64,
    }
    #[repr(C)]
    pub struct Rusage {
        pub ru_utime: Timeval,
        pub ru_stime: Timeval,
        pub ru_maxrss: i64,
        pub rest: [i64; 16],
    }
    unsafe extern "C" {
        pub fn getrusage(who: i32, usage: *mut Rusage) -> i32;
    }
}

#[cfg(target_os = "macos")]
pub mod mac {
    unsafe extern "C" {
        fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut u64) -> i32;
    }
    /// A process's physical footprint (`ri_phys_footprint` of `rusage_info_v2`), MB.
    pub fn footprint(pid: i32) -> Option<f64> {
        let mut buf = [0u64; 64];
        // rusage_info_v2: uuid (16 bytes), then u64s: user, system, idle wakeups, interrupt wakeups,
        // pageins, wired, resident, phys_footprint …
        // SAFETY: `buf` is 512 bytes, larger than rusage_info_v2, and writable for the call.
        (unsafe { proc_pid_rusage(pid, 2, buf.as_mut_ptr()) } == 0).then(|| buf[2 + 7] as f64 / 1e6)
    }
}

#[cfg(windows)]
mod win {
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set: usize,
        working_set: usize,
        quota_peak_paged: usize,
        quota_paged: usize,
        quota_peak_nonpaged: usize,
        quota_nonpaged: usize,
        pagefile: usize,
        peak_pagefile: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(process: isize, counters: *mut Counters, cb: u32) -> i32;
    }
    /// (working set, peak working set), MB.
    pub fn memory() -> (f64, f64) {
        let mut c = Counters { cb: std::mem::size_of::<Counters>() as u32, ..Default::default() };
        // SAFETY: `c` is a writable PROCESS_MEMORY_COUNTERS of the size passed; the process handle is a pseudo-handle.
        unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
        (c.working_set as f64 / 1e6, c.peak_working_set as f64 / 1e6)
    }
}

/// `--json <file>` from the command line (removed from `args`), if given.
pub fn json_arg(args: &mut Vec<String>) -> Option<PathBuf> {
    let i = args.iter().position(|a| a == "--json")?;
    args.remove(i);
    (i < args.len()).then(|| PathBuf::from(args.remove(i)))
}

/// A `--name value` option (removed from `args`).
pub fn opt(args: &mut Vec<String>, name: &str) -> Option<String> {
    let i = args.iter().position(|a| a == name)?;
    args.remove(i);
    (i < args.len()).then(|| args.remove(i))
}

/// A `--flag` (removed from `args`).
pub fn flag(args: &mut Vec<String>, name: &str) -> bool {
    let i = args.iter().position(|a| a == name);
    if let Some(i) = i {
        args.remove(i);
    }
    i.is_some()
}

/// Write the result for `cargo xtask perf` (pretty JSON), adding the machine and peak memory.
pub fn write_json(path: Option<&PathBuf>, mut v: serde_json::Value) {
    let Some(path) = path else { return };
    if let Some(o) = v.as_object_mut() {
        o.insert("threads".into(), rayon::current_num_threads().into());
        o.insert("peak_rss_mb".into(), peak_rss_mb().into());
    }
    std::fs::write(path, serde_json::to_vec_pretty(&v).unwrap()).expect("write --json file");
}
