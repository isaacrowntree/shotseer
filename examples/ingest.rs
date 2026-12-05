//! ingest: import throughput against the reader's own speed (T5 in docs/research/best-in-class-2026-11-27.md).
//!
//! ```text
//! ingest <card> <dest> --mode raw|copy|verify|backup [--max-gb G] [--json <file>]
//! ```
//! - `raw`: read the selected files once, sequentially, bypassing the OS cache (`F_NOCACHE` on macOS,
//!   `FILE_FLAG_NO_BUFFERING` on Windows): the reader's MB/s, the baseline.
//! - `copy` / `verify`: `plan::execute` into `<dest>/photos` with verification off / on.
//! - `backup`: verify on, plus a second destination (`<dest>/backup`).
//!
//! Takes whole shots (RAW + JPEG) from the start of the card up to `--max-gb` (default 8). For cold numbers run
//! each mode on a freshly attached disk image (`cargo xtask perf` does). `<dest>` is emptied first and removed
//! after; it must not exist, be empty, or have been made by this tool.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a benchmark or check run by hand: a panic is its error report")]
#[path = "perfkit/mod.rs"]
mod perfkit;

use serde_json::json;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Read a file start to end without filling the OS cache; returns bytes read.
fn read_uncached(p: &Path, buf: &mut [u8]) -> u64 {
    use std::io::Read;
    #[cfg(windows)]
    let mut f = {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_NO_BUFFERING | FILE_FLAG_SEQUENTIAL_SCAN: reads must be sector-aligned (the buffer is).
        std::fs::OpenOptions::new().read(true).custom_flags(0x2000_0000 | 0x0800_0000).open(p).expect("open")
    };
    #[cfg(not(windows))]
    let mut f = std::fs::File::open(p).expect("open");
    #[cfg(target_os = "macos")]
    // SAFETY: fcntl(F_NOCACHE) on a descriptor `f` owns for the duration of the call.
    unsafe {
        use std::os::fd::AsRawFd;
        libc::fcntl(f.as_raw_fd(), libc::F_NOCACHE, 1);
    }
    let mut n = 0u64;
    loop {
        match f.read(buf) {
            Ok(0) => break,
            Ok(k) => n += k as u64,
            Err(e) => panic!("reading {}: {e}", p.display()),
        }
    }
    n
}

fn main() {
    let mut a: Vec<String> = std::env::args().skip(1).collect();
    let json_out = perfkit::json_arg(&mut a);
    let mode = perfkit::opt(&mut a, "--mode").unwrap_or_else(|| "copy".into());
    let max_gb: f64 = perfkit::opt(&mut a, "--max-gb").and_then(|v| v.parse().ok()).unwrap_or(8.0);
    let (card, dest) = match &a[..] {
        [c, d] => (PathBuf::from(c), PathBuf::from(d)),
        _ => panic!("usage: ingest <card> <dest> --mode raw|copy|verify|backup [--max-gb G] [--json <file>]"),
    };

    // Whole shots, in card order, up to the size cap.
    let items = shotseer::card::scan(&card);
    let mut groups: BTreeMap<String, u64> = BTreeMap::new();
    for i in &items {
        *groups.entry(i.group.clone()).or_default() += i.size;
    }
    let (mut take, mut bytes) = (HashSet::new(), 0u64);
    for (g, b) in groups {
        if bytes as f64 >= max_gb * 1e9 {
            break;
        }
        bytes += b;
        take.insert(g);
    }
    let items: Vec<_> = items.into_iter().filter(|i| take.contains(&i.group)).collect();
    let files = items.len();

    let t = Instant::now();
    let (moved, verified, errors) = if mode == "raw" {
        // 8 MB, 4 KB-aligned (unbuffered reads on Windows need sector alignment).
        let mut raw = vec![0u8; (8 << 20) + 4096];
        let off = raw.as_ptr().align_offset(4096);
        let buf = &mut raw[off..off + (8 << 20)];
        let mut paths: Vec<&Path> = items.iter().map(|i| i.path.as_path()).collect();
        paths.sort();
        (paths.iter().map(|p| read_uncached(p, buf)).sum::<u64>(), 0, 0)
    } else {
        if dest.exists() {
            let empty = std::fs::read_dir(&dest).map(|mut r| r.next().is_none()).unwrap_or(false);
            assert!(empty || dest.join(".ingest").exists(), "{} exists and wasn't made by ingest: not touching it", dest.display());
            std::fs::remove_dir_all(&dest).unwrap();
        }
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join(".ingest"), "").unwrap();
        let opts = shotseer::plan::PlanOptions {
            photos: Some(shotseer::plan::StreamOptions {
                dest: dest.join("photos"),
                layout: "{year}/{date}".into(),
                keep_companions: true,
                backup: (mode == "backup").then(|| dest.join("backup")),
            }),
            videos: None,
            day_starts_at_hour: 5,
            mode: shotseer::plan::Mode::Copy,
            only_groups: None,
            day_names: Default::default(),
            video_names: Default::default(),
            segment: None,
            verify: mode != "copy",
        };
        let plan = shotseer::plan::build_from_items(&card, items, &opts).expect("plan");
        let out = shotseer::plan::execute(plan, &shotseer::plan::Progress::default());
        (out.bytes, out.verified, out.errors.len())
    };
    let secs = t.elapsed().as_secs_f64();
    if mode != "raw" {
        let _ = std::fs::remove_dir_all(&dest);
    }
    let mbs = moved as f64 / 1e6 / secs;
    println!("{mode:<7} {files} files, {:.2} GB in {secs:.1} s: {mbs:.0} MB/s ({verified} verified, {errors} errors)", moved as f64 / 1e9);
    perfkit::write_json(
        json_out.as_ref(),
        json!({ "bench": "ingest", "mode": mode, "files": files, "bytes": moved, "secs": secs, "mb_s": mbs, "verified": verified, "errors": errors }),
    );
}
