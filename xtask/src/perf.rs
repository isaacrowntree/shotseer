//! `cargo xtask perf [--check] [--size 2k|10k|50k] [--runs N] [--only bench,cull,search,ingest,video,app] [--ai] [--reuse] [--clean]`
//!
//! The performance harness of docs/research/best-in-class-2026-11-27.md §3 (stream PERF):
//! 1. builds the release app and the benchmark examples;
//! 2. makes the synthetic library and card (`examples/perfcard.rs`) on disk images (macOS: APFS sparse images,
//!    the library's at `<scratch>/mnt`, detached + reattached before every measured run so its cache is cold; the
//!    card's attached at the moment of "insertion", a real mount; elsewhere plain scratch folders);
//! 3. runs the library benches (`bench`, `cullbench`, `searchbench`, `ingest`, `vframe`);
//! 4. launches the release app with `SHOTSEER_PERF` + `SHOTSEER_PERF_SCRIPT` (it drives itself: `card`, then `day`),
//!    a fresh home folder per run (empty thumbnail cache), and samples the memory of the whole process tree
//!    (macOS: the app and every WebKit process it is responsible for, physical footprint; Windows: Shotseer.exe and
//!    its WebView2 children, private bytes) every 250 ms;
//! 5. writes `docs/research/perf/results/<date>-<host>-<size>.json`, appends a row to `docs/research/perf/README.md`,
//!    and with `--check` fails when a budget in `docs/research/perf/budgets.toml` is exceeded by more than 15 %.
//!
//! Never touches real media: everything lives in a scratch folder (`SHOTSEER_PERF_DIR`, default `<temp>/shotseer-perf`)
//! and the image mounted there. Not part of
//! `check` or CI (minutes long, and noisy on shared runners). `--clean` detaches and deletes the image and scratch.
use super::{app, cargo, output, root, run, which};
use anyhow::{Context, Result, bail};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, Seek};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const EXAMPLES: &[&str] = &["perfcard", "bench", "ingest", "cullbench", "searchbench", "vframe"];
/// A budget fails `--check` only when it's missed by more than this share.
const SLACK: f64 = 0.15;

struct Opts {
    check: bool,
    size: String,
    runs: usize,
    only: Option<Vec<String>>,
    ai: bool,
    reuse: bool,
}

impl Opts {
    fn wants(&self, part: &str) -> bool {
        self.only.as_ref().is_none_or(|o| o.iter().any(|x| x == part))
    }
}

/// (card shots, library shots, days to browse after the big day) per size.
fn size_params(size: &str) -> Result<(usize, usize, usize)> {
    Ok(match size {
        "2k" => (2_000, 3_000, 0),
        "10k" => (10_000, 10_000, 3),
        "50k" => (50_000, 50_000, 3),
        _ => bail!("--size is 2k, 10k or 50k"),
    })
}

pub(crate) fn perf(args: &[String]) -> Result<()> {
    let val = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    if args.iter().any(|a| a == "--clean") {
        return clean();
    }
    let o = Opts {
        check: args.iter().any(|a| a == "--check"),
        size: val("--size").unwrap_or_else(|| "2k".into()),
        runs: val("--runs").and_then(|v| v.parse().ok()).unwrap_or(3),
        only: val("--only").map(|v| v.split(',').map(str::to_string).collect()),
        ai: args.iter().any(|a| a == "--ai"),
        reuse: args.iter().any(|a| a == "--reuse"),
    };
    let (card_shots, lib_shots, browse_days) = size_params(&o.size)?;

    // 1. Release builds.
    let mut c = cargo();
    c.args(["build", "-q", "--release", "-p", "shotseer"]);
    for e in EXAMPLES {
        c.args(["--example", e]);
    }
    run(&mut c)?;
    let app_ok = cfg!(any(target_os = "macos", windows));
    if app_ok && o.wants("app") {
        app()?;
    }

    // 2. Fixtures on the disk image.
    let scratch = scratch();
    std::fs::create_dir_all(&scratch)?;
    // Measure copies of the binaries: another worktree's build into a shared target dir can't swap them mid-run.
    let bin = scratch.join("bin");
    std::fs::create_dir_all(&bin)?;
    let exe = |name: &str| if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
    for e in EXAMPLES {
        std::fs::copy(target_dir().join("release/examples").join(exe(e)), bin.join(exe(e)))?;
    }
    if app_ok && o.wants("app") {
        std::fs::copy(target_dir().join("release").join(exe("Shotseer")), bin.join(exe("Shotseer")))?;
    }
    let vol = Volume::new(&scratch, "lib")?;
    vol.attach()?;
    let mnt = vol.mount.clone();
    let card = CardSlot::new(&scratch, &mnt)?;
    let settings = scratch.join("settings.json");
    // The library (and settings) and the card are made separately: the card has a volume of its own.
    let stamp = format!("library {lib_shots} raw 24 MB v3\n");
    if std::fs::read_to_string(mnt.join(".fixture")).ok().as_deref() != Some(stamp.as_str()) || !settings.is_file() {
        let _ = std::fs::remove_file(mnt.join(".fixture"));
        free_space_check(&mnt, card_shots + lib_shots)?;
        run(Command::new(example("perfcard"))
            .arg(mnt.join("stub"))
            .args(["--shots", "0", "--library-shots", &lib_shots.to_string(), "--raw-mb", "24"])
            .arg("--library")
            .arg(mnt.join("library"))
            .arg("--settings")
            .arg(&settings))?;
        std::fs::write(mnt.join(".fixture"), &stamp)?;
    }
    let card_dir = card.access()?;
    let stamp = format!("card {card_shots} raw 24 MB v3\n");
    let mark = card_dir.with_extension("fixture");
    if std::fs::read_to_string(&mark).ok().as_deref() != Some(stamp.as_str()) {
        let _ = std::fs::remove_file(&mark);
        run(Command::new(example("perfcard")).arg(&card_dir).args(["--shots", &card_shots.to_string(), "--raw-mb", "24"]))?;
        std::fs::write(&mark, &stamp)?;
    }
    card.eject()?;
    let big_day = biggest_day(&mnt.join("library")).context("no library day in the fixture")?;

    // 3. Library benches.
    let mut benches = Map::new();
    let out = scratch.join("out");
    std::fs::create_dir_all(&out)?;
    let bench_json = |name: &str| out.join(format!("{name}.json"));
    // --reuse: take a bench's result from the last run instead of running it again (e.g. after the app part failed).
    let reuse = |name: &str| o.reuse && bench_json(name).is_file();
    if o.wants("bench") && reuse("bench") {
        benches.insert("bench".into(), read_json(&bench_json("bench"))?);
    } else if o.wants("bench") {
        wait_quiet();
        vol.remount()?;
        run(Command::new(example("bench")).arg(&big_day).arg("300").arg("--json").arg(bench_json("bench")))?;
        benches.insert("bench".into(), loaded(read_json(&bench_json("bench"))?));
    }
    if o.wants("cull") && reuse("cull") {
        benches.insert("cull".into(), read_json(&bench_json("cull"))?);
    } else if o.wants("cull") {
        wait_quiet();
        vol.remount()?;
        run(Command::new(example("cullbench")).arg(&big_day).arg("--json").arg(bench_json("cull")))?;
        benches.insert("cull".into(), loaded(read_json(&bench_json("cull"))?));
    }
    if o.wants("search") && reuse("search") {
        benches.insert("search".into(), read_json(&bench_json("search"))?);
    } else if o.wants("search") {
        wait_quiet();
        run(Command::new(example("searchbench"))
            .args(["--vectors", "50000", "--files"])
            .arg(&big_day)
            .arg("--json")
            .arg(bench_json("search")))?;
        benches.insert("search".into(), loaded(read_json(&bench_json("search"))?));
    }
    if o.wants("ingest") && ["raw", "copy", "verify", "backup"].iter().all(|m| reuse(&format!("ingest-{m}"))) {
        let mut modes = Map::new();
        for m in ["raw", "copy", "verify", "backup"] {
            modes.insert(m.into(), read_json(&bench_json(&format!("ingest-{m}")))?);
        }
        benches.insert("ingest".into(), Value::Object(modes));
    } else if o.wants("ingest") && free_gb(&scratch).is_some_and(|gb| gb < 40.0) {
        // The backup mode writes 2 × 8 GB to the host disk: never squeeze a machine that's nearly full.
        eprintln!("perf: skipping ingest: under 40 GB free on the scratch disk");
        benches.insert("ingest".into(), json!({ "skipped": "under 40 GB free on the scratch disk" }));
    } else if o.wants("ingest") {
        let mut modes = Map::new();
        for mode in ["raw", "copy", "verify", "backup"] {
            wait_quiet();
            card.eject()?;
            vol.remount()?;
            let card_dir = card.access()?;
            let j = bench_json(&format!("ingest-{mode}"));
            run(Command::new(example("ingest"))
                .arg(&card_dir)
                .arg(scratch.join("ingest-dest"))
                .args(["--mode", mode, "--max-gb", "8", "--json"])
                .arg(&j))?;
            modes.insert(mode.into(), loaded(read_json(&j)?));
        }
        card.eject()?;
        benches.insert("ingest".into(), Value::Object(modes));
    }
    if o.wants("video") && reuse("video") {
        benches.insert("video".into(), read_json(&bench_json("video"))?);
    } else if o.wants("video")
        && let Some(clip) = hevc_clip(&scratch)
    {
        let mut ms = vec![];
        for _ in 0..3 {
            let s = output(Command::new(example("vframe")).arg(&out).arg(&clip))?;
            if let Some(d) = s.lines().last().and_then(|l| l.rsplit(" in ").next()) {
                ms.push(parse_duration_ms(d));
            }
        }
        let v = loaded(json!({ "clip": "3840x2160 HEVC 10-bit 4:2:2, 2 s", "ms": ms }));
        std::fs::write(bench_json("video"), serde_json::to_vec_pretty(&v)?)?;
        benches.insert("video".into(), v);
    }

    // 4. The app, driving itself.
    let mut app_runs: Vec<Value> = vec![];
    let mut app_skipped: Option<String> = None;
    if app_ok && o.wants("app") {
        'runs: for i in 0..o.runs {
            for script in ["card", "day"] {
                // A locked screen leaves the page without frames, and WebKit holds back its image loads: wait for the
                // owner (up to 15 minutes), else leave the app scenarios out.
                let t = Instant::now();
                if screen_locked() {
                    eprintln!("perf: the screen is locked; the app scenarios wait for it to be unlocked (15 min)…");
                }
                while screen_locked() && t.elapsed() < Duration::from_secs(900) {
                    std::thread::sleep(Duration::from_secs(5));
                }
                if screen_locked() {
                    app_skipped = Some(format!("screen locked: {} of {} app runs done", app_runs.len(), o.runs * 2));
                    eprintln!("perf: still locked; skipping the rest of the app scenarios");
                    break 'runs;
                }
                wait_quiet();
                card.eject()?;
                vol.remount()?;
                let r = app_run(&scratch, &card, &settings, script, browse_days, o.ai, i)?;
                eprintln!("perf: {script} run {}: {}", i + 1, r["metrics"]);
                app_runs.push(r);
            }
        }
    } else if !app_ok {
        eprintln!("perf: app scenarios need macOS or Windows (run there natively; WSL can't drive the Windows app's trace)");
    }
    card.eject()?;
    vol.detach();

    // 5. Results.
    let metrics = metrics(&benches, &app_runs, &o);
    let budgets = budgets()?;
    let (verdicts, failed) = judge(&metrics, &budgets);
    let host = host();
    let date = today();
    let sha = output(Command::new("git").current_dir(root()).args(["rev-parse", "--short", "HEAD"])).unwrap_or_default();
    let dirty = !output(Command::new("git").current_dir(root()).args(["status", "--porcelain", "--untracked-files=no"]))
        .unwrap_or_default()
        .is_empty();
    let result = json!({
        "date": date, "host": host, "commit": sha, "dirty": dirty, "size": o.size,
        "fixture": { "card_shots": card_shots, "library_shots": lib_shots, "big_day": big_day.file_name().map(|n| n.to_string_lossy().into_owned()), "raw_mb": 24, "px": "7008x4672" },
        "machine": machine(), "ai": o.ai, "runs": o.runs,
        "cold": if cfg!(target_os = "macos") { "disk image reattached before every run; the host may still cache the image's blocks" } else { "scratch folder: OS cache not cleared" },
        "app_skipped": app_skipped, "metrics": metrics, "verdicts": verdicts, "benches": benches, "app_runs": app_runs,
    });
    let dir = root().join("docs/research/perf/results");
    std::fs::create_dir_all(&dir)?;
    let file = dir.join(format!("{date}-{host}-{}.json", o.size));
    std::fs::write(&file, serde_json::to_vec_pretty(&result)?)?;
    readme_row(&result, &file)?;
    print_table(&verdicts);
    eprintln!("perf: wrote {}", file.display());
    if o.check && !failed.is_empty() {
        bail!("over budget by more than {:.0}%: {}", SLACK * 100.0, failed.join(", "));
    }
    Ok(())
}

// ---------- helpers ----------

fn target_dir() -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("target"))
}

/// Scratch for the fixture, runs and binaries: `SHOTSEER_PERF_DIR`, else `<temp>/shotseer-perf` (never inside a
/// cargo target dir, which other worktrees share and sweep).
fn scratch() -> PathBuf {
    let p = std::env::var_os("SHOTSEER_PERF_DIR").map(PathBuf::from).unwrap_or_else(|| std::env::temp_dir().join("shotseer-perf"));
    let _ = std::fs::create_dir_all(&p);
    // The real path (macOS's /var is /private/var): `mount` lists mount points by it.
    std::fs::canonicalize(&p).unwrap_or(p)
}

fn example(name: &str) -> PathBuf {
    scratch().join("bin").join(if cfg!(windows) { format!("{name}.exe") } else { name.to_string() })
}

/// A bench's result with the machine's load average when it finished (1 minute: about the bench's own span).
fn loaded(mut v: Value) -> Value {
    if let Some(o) = v.as_object_mut() {
        o.insert("load_avg_after".into(), json!(load_average()));
    }
    v
}

fn read_json(p: &Path) -> Result<Value> {
    Ok(serde_json::from_slice(&std::fs::read(p).with_context(|| format!("reading {}", p.display()))?)?)
}

fn now_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64() * 1e3).unwrap_or(0.0)
}

/// Today (UTC) as YYYY-MM-DD.
fn today() -> String {
    let days = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() / 86_400).unwrap_or(0) as i64;
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{m:02}-{d:02}", yoe + era * 400 + i64::from(m <= 2))
}

fn host() -> String {
    let h = std::env::var("COMPUTERNAME").ok().or_else(|| output(Command::new("hostname").arg("-s")).ok()).unwrap_or_else(|| "host".into());
    h.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

fn machine() -> Value {
    let (cpu, mem) = if cfg!(target_os = "macos") {
        (
            output(Command::new("sysctl").args(["-n", "machdep.cpu.brand_string"])).unwrap_or_default(),
            output(Command::new("sysctl").args(["-n", "hw.memsize"])).ok().and_then(|m| m.parse::<f64>().ok()).map(|b| b / 1e9),
        )
    } else {
        (std::env::var("PROCESSOR_IDENTIFIER").unwrap_or_default(), None)
    };
    let os = if cfg!(target_os = "macos") {
        format!("macOS {}", output(Command::new("sw_vers").arg("-productVersion")).unwrap_or_default())
    } else {
        std::env::consts::OS.to_string()
    };
    json!({ "cpu": cpu, "cores": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0), "mem_gb": mem, "os": os })
}

/// Wait (up to 5 minutes) until no compiler is running: other worktrees share this machine.
fn wait_quiet() {
    if cfg!(windows) {
        return;
    }
    let t = Instant::now();
    let busy = || Command::new("pgrep").args(["-x", "rustc"]).output().is_ok_and(|o| !o.stdout.is_empty());
    let mut said = false;
    while busy() && t.elapsed() < Duration::from_secs(300) {
        if !said {
            eprintln!("perf: waiting for rustc to finish (other builds make timings noisy)…");
            said = true;
        }
        std::thread::sleep(Duration::from_secs(5));
    }
}

/// Free space where `p` lives, GB (None where `df` isn't available).
fn free_gb(p: &Path) -> Option<f64> {
    let df = output(Command::new("df").arg("-k").arg(p)).ok()?;
    df.lines().nth(1)?.split_whitespace().nth(3)?.parse::<f64>().ok().map(|kb| kb / 1e6)
}

fn free_space_check(mnt: &Path, shots: usize) -> Result<()> {
    if !cfg!(unix) {
        return Ok(());
    }
    // Clones cost a block or two per file (plus templates); the host disk holds the image.
    let df = output(Command::new("df").arg("-k").arg(mnt))?;
    let avail_gb = df.lines().nth(1).and_then(|l| l.split_whitespace().nth(3)).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0) / 1e6;
    let need = 5.0 + shots as f64 * 2.0 * 16e3 / 1e9;
    if avail_gb < need + 20.0 {
        bail!("only {avail_gb:.0} GB free where the fixture goes; it needs about {need:.0} GB plus 20 GB to spare");
    }
    Ok(())
}

/// The library day folder with the most files.
fn biggest_day(lib: &Path) -> Option<PathBuf> {
    let mut best: Option<(usize, PathBuf)> = None;
    for y in std::fs::read_dir(lib).ok()?.flatten().filter(|e| e.path().is_dir()) {
        for d in std::fs::read_dir(y.path()).ok()?.flatten().filter(|e| e.path().is_dir()) {
            let n = std::fs::read_dir(d.path()).map(|r| r.count()).unwrap_or(0);
            if best.as_ref().is_none_or(|b| n > b.0) {
                best = Some((n, d.path()));
            }
        }
    }
    best.map(|b| b.1)
}

/// The card. macOS: a disk image of its own, attached to "insert" it (a real mount: DiskArbitration sees it,
/// and its cache starts cold). Elsewhere a folder renamed into the place `SHOTSEER_CARD_ROOTS` watches.
struct CardSlot {
    vol: Volume,
    /// Where the app looks for it (`SHOTSEER_CARD_ROOTS`).
    root: PathBuf,
    /// Where it waits while "out" (folder mode).
    out: PathBuf,
}

impl CardSlot {
    fn new(scratch: &Path, lib_mnt: &Path) -> Result<CardSlot> {
        let vol = Volume::new(scratch, "card")?;
        Ok(if vol.image.is_some() {
            CardSlot { root: vol.mount.join("card"), out: vol.mount.join("card"), vol }
        } else {
            CardSlot { root: lib_mnt.join("card"), out: lib_mnt.join("card-out"), vol }
        })
    }

    /// Readable, not inserted: the card's folder (for making it and for `ingest`).
    fn access(&self) -> Result<PathBuf> {
        self.eject()?;
        self.vol.attach()?;
        Ok(self.out.clone())
    }

    /// Insert the card; returns when (epoch ms) it appeared: the moment the mount point became another volume
    /// (watched while `hdiutil attach` runs, which returns a while after the mount), or the rename.
    fn insert(&self) -> Result<f64> {
        if self.vol.image.is_none() {
            std::fs::rename(&self.out, &self.root)?;
            return Ok(now_ms());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let mount = self.vol.mount.clone();
            std::fs::create_dir_all(&mount)?;
            let dev0 = std::fs::metadata(&mount)?.dev();
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let watch = {
                let stop = stop.clone();
                std::thread::spawn(move || {
                    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                        if std::fs::metadata(&mount).is_ok_and(|m| m.dev() != dev0) {
                            return Some(now_ms());
                        }
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    None
                })
            };
            let r = self.vol.attach();
            let done = now_ms();
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            r?;
            Ok(watch.join().ok().flatten().unwrap_or(done))
        }
        #[cfg(not(unix))]
        {
            self.vol.attach()?;
            Ok(now_ms())
        }
    }

    fn eject(&self) -> Result<()> {
        if self.vol.image.is_some() {
            self.vol.detach();
        } else if self.root.exists() {
            std::fs::rename(&self.root, &self.out)?;
        }
        Ok(())
    }
}

/// A 2 s 4K 10-bit 4:2:2 HEVC clip like a Sony A7 V's (T20), made once with ffmpeg (None without ffmpeg/x265).
fn hevc_clip(scratch: &Path) -> Option<PathBuf> {
    let clip = scratch.join("a7v-422.mp4");
    if clip.is_file() {
        return Some(clip);
    }
    let ok = Command::new(which("ffmpeg")?)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=size=3840x2160:rate=25:duration=2"])
        .args(["-c:v", "libx265", "-pix_fmt", "yuv422p10le", "-x265-params", "log-level=error"])
        .arg(&clip)
        .status()
        .is_ok_and(|s| s.success());
    ok.then_some(clip)
}

/// "123.4ms" / "1.2s" / "850µs" (Rust's Duration Debug) → ms.
fn parse_duration_ms(s: &str) -> f64 {
    let s = s.trim();
    let num = |t: &str| t.parse::<f64>().unwrap_or(f64::NAN);
    if let Some(v) = s.strip_suffix("ms") {
        num(v)
    } else if let Some(v) = s.strip_suffix("µs") {
        num(v) / 1e3
    } else if let Some(v) = s.strip_suffix("ns") {
        num(v) / 1e6
    } else if let Some(v) = s.strip_suffix('s') {
        num(v) * 1e3
    } else {
        f64::NAN
    }
}

// ---------- the disk image ----------

/// Where the fixture lives: an APFS sparse image on macOS (detached and reattached for cold runs),
/// a plain folder elsewhere.
struct Volume {
    image: Option<PathBuf>,
    mount: PathBuf,
}

impl Volume {
    fn new(scratch: &Path, name: &str) -> Result<Volume> {
        let mount = scratch.join(if name == "lib" { "mnt".to_string() } else { format!("mnt-{name}") });
        if !cfg!(target_os = "macos") {
            std::fs::create_dir_all(&mount)?;
            return Ok(Volume { image: None, mount });
        }
        let image = scratch.join(format!("perf-{name}.sparseimage"));
        if !image.exists() {
            run(Command::new("hdiutil")
                .args(["create", "-quiet", "-size", "500g", "-type", "SPARSE", "-fs", "APFS", "-volname"])
                .arg(format!("ShotseerPerf-{name}"))
                .arg(&image))?;
        }
        Ok(Volume { image: Some(image), mount })
    }

    fn attached(&self) -> bool {
        self.image.is_none() || output(&mut Command::new("mount")).is_ok_and(|m| m.contains(&format!(" on {} ", self.mount.display())))
    }

    fn attach(&self) -> Result<()> {
        let Some(img) = &self.image else { return Ok(()) };
        if self.attached() {
            return Ok(());
        }
        std::fs::create_dir_all(&self.mount)?;
        output(
            Command::new("hdiutil")
                .args(["attach", "-quiet", "-nobrowse", "-noverify", "-owners", "on", "-mountpoint"])
                .arg(&self.mount)
                .arg(img),
        )?;
        // Keep Spotlight off the fixture.
        let _ = std::fs::write(self.mount.join(".metadata_never_index"), "");
        let _ = Command::new("mdutil").args(["-i", "off"]).arg(&self.mount).output();
        Ok(())
    }

    fn detach(&self) {
        if self.image.is_none() || !self.attached() {
            return;
        }
        for i in 0..10 {
            let mut c = Command::new("hdiutil");
            c.args(["detach", "-quiet"]);
            if i >= 5 {
                c.arg("-force");
            }
            if c.arg(&self.mount).status().is_ok_and(|s| s.success()) {
                return;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        eprintln!("perf: couldn't detach {}", self.mount.display());
    }

    /// Detach and attach again: the volume's file cache starts empty.
    fn remount(&self) -> Result<()> {
        self.detach();
        self.attach()
    }
}

fn clean() -> Result<()> {
    let scratch = scratch();
    Volume::new(&scratch, "lib")?.detach();
    Volume::new(&scratch, "card")?.detach();
    if scratch.exists() {
        std::fs::remove_dir_all(&scratch)?;
    }
    eprintln!("perf: removed {}", scratch.display());
    Ok(())
}

// ---------- the app run ----------

#[derive(Debug, Clone)]
struct Mark {
    name: String,
    t: f64,
    data: Map<String, Value>,
}

impl Mark {
    fn num(&self, k: &str) -> Option<f64> {
        self.data.get(k)?.as_f64()
    }
}

/// One memory sample of the app's process tree: (epoch ms, total MB, app MB).
type Sample = (f64, f64, f64);

/// Launch the release app on scenario `script`, sample memory until it says `script_done` (or times out),
/// and turn its trace into metrics.
fn app_run(scratch: &Path, card: &CardSlot, settings: &Path, script: &str, browse_days: usize, ai: bool, i: usize) -> Result<Value> {
    let dir = scratch.join("runs").join(format!("{script}-{i}"));
    if dir.exists() {
        std::fs::remove_dir_all(&dir)?;
    }
    let home = dir.join("home");
    std::fs::create_dir_all(&home)?;
    let cfg = dir.join("settings.json");
    std::fs::copy(settings, &cfg)?;
    let trace = dir.join("trace.jsonl");
    std::fs::write(&trace, "")?;
    let exe = scratch.join("bin").join(if cfg!(windows) { "Shotseer.exe" } else { "Shotseer" });
    let mut c = Command::new(&exe);
    let args = json!({ "idle_s": 10, "steps": 100, "zooms": 5, "marks": 50, "scroll_s": 10, "browse_days": browse_days, "page_s": 120 });
    c.env("SHOTSEER_PERF", &trace)
        .env("SHOTSEER_PERF_SCRIPT", script)
        .env("SHOTSEER_PERF_ARGS", args.to_string())
        .env("SHOTSEER_CONFIG", &cfg)
        .env("SHOTSEER_TEST_INSTANCE", "1")
        .env("SHOTSEER_CARD_ROOTS", if script == "card" { card.root.clone() } else { dir.join("no-card") });
    if cfg!(target_os = "macos") {
        // A home of its own: empty thumbnail and cull caches, no settings or WebKit data from earlier runs. The
        // installed components are linked in read-only (the AI model only with --ai: indexing would otherwise run
        // through the whole run and dominate memory).
        let real = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        let support = home.join("Library/Application Support/shotseer");
        std::fs::create_dir_all(support.join("components"))?;
        std::fs::create_dir_all(home.join("Library/Caches"))?;
        let real_support = real.join("Library/Application Support/shotseer");
        let mut link = vec!["components/ffmpeg"];
        if ai {
            link.extend(["components/ai-model", "models"]);
        }
        for l in link {
            if real_support.join(l).exists() {
                #[cfg(unix)]
                std::os::unix::fs::symlink(real_support.join(l), support.join(l))?;
            }
        }
        c.env("HOME", &home);
    }
    let locked = screen_locked();
    let before: std::collections::HashSet<i32> = all_pids().into_iter().collect();
    let load = load_average();
    let launched = now_ms();
    // Quit exactly this process however the run ends (an error, a timeout, a panic).
    let mut child = Launched(c.spawn().with_context(|| format!("starting {}", exe.display()))?);
    let child = &mut child.0;
    let pid = child.id() as i32;
    // Keep the display awake (a sleeping display throttles the webview's frames).
    let caffeinate =
        cfg!(target_os = "macos").then(|| Command::new("caffeinate").args(["-dimsu", "-w", &pid.to_string()]).spawn().ok()).flatten();

    let mut samples: Vec<Sample> = vec![];
    let mut marks: Vec<Mark> = vec![];
    let mut file = std::fs::File::open(&trace)?;
    let mut pos = 0u64;
    let mut inserted = false;
    let deadline = Instant::now() + Duration::from_secs(30 * 60);
    let mut last_sample = Instant::now() - Duration::from_secs(1);
    let mut done = false;
    while Instant::now() < deadline {
        if let Ok(Some(_)) = child.try_wait() {
            eprintln!("perf: the app exited early");
            break;
        }
        if last_sample.elapsed() >= Duration::from_millis(250) {
            last_sample = Instant::now();
            if let Some((total, own)) = tree_memory(pid, &before) {
                samples.push((now_ms(), total, own));
            }
        }
        // New trace lines.
        if file.seek(std::io::SeekFrom::Start(pos)).is_err() {
            break;
        }
        let mut r = std::io::BufReader::new(&file);
        let mut line = String::new();
        while r.read_line(&mut line).unwrap_or(0) > 0 {
            if !line.ends_with('\n') {
                break; // a line still being written
            }
            pos += line.len() as u64;
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                let m = Mark {
                    name: v["name"].as_str().unwrap_or_default().to_string(),
                    t: v["t"].as_f64().unwrap_or(0.0),
                    data: v["data"].as_object().cloned().unwrap_or_default(),
                };
                if m.name == "idle_end" && script == "card" && !inserted {
                    // "Insert" the card.
                    match card.insert() {
                        Ok(t) => marks.push(Mark { name: "card_inserted".into(), t, data: Map::new() }),
                        Err(e) => eprintln!("perf: couldn't insert the card: {e:#}"),
                    }
                    inserted = true;
                }
                done |= m.name == "script_done";
                marks.push(m);
            }
            line.clear();
        }
        if done {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    if let Some((total, own)) = tree_memory(pid, &before) {
        samples.push((now_ms(), total, own));
    }
    stop(child);
    if let Some(mut c) = caffeinate {
        let _ = c.kill();
    }
    let thumbs_mb = dir_size(&home.join("Library/Caches/shotseer/thumbs")) as f64 / 1e6;
    let cull_mb = std::fs::metadata(home.join("Library/Caches/shotseer/cull-v5.json")).map(|m| m.len() as f64 / 1e6).unwrap_or(0.0);
    let metrics = run_metrics(script, launched, &marks, &samples, thumbs_mb, cull_mb);
    let errors: Vec<&str> =
        marks.iter().map(|m| m.name.as_str()).filter(|n| n.starts_with("timeout:") || n.starts_with("script_error")).collect();
    let _ = std::fs::remove_dir_all(&home);
    Ok(json!({
        "script": script, "run": i, "completed": done, "screen_locked": locked, "load_avg_at_start": load, "errors": errors, "metrics": metrics,
        "memory": { "samples": samples.len(), "peak_mb": samples.iter().map(|s| s.1).fold(0.0, f64::max) },
        "trace": trace.strip_prefix(root()).unwrap_or(&trace).display().to_string(),
    }))
}

/// The 1-minute load average (other builds on the machine show up here; kept with each run).
fn load_average() -> Option<f64> {
    if cfg!(windows) {
        return None;
    }
    let s = output(Command::new("sysctl").args(["-n", "vm.loadavg"]))
        .or_else(|_| std::fs::read_to_string("/proc/loadavg").map_err(anyhow::Error::from))
        .ok()?;
    s.trim_start_matches('{').split_whitespace().next()?.parse().ok()
}

/// Is the Mac's screen locked (no frames drawn; timing still works with background throttling off)?
fn screen_locked() -> bool {
    cfg!(target_os = "macos")
        && output(Command::new("ioreg").args(["-n", "Root", "-d1"]))
            .is_ok_and(|o| o.lines().any(|l| l.contains("\"IOConsoleLocked\" = Yes")))
}

/// The app under test: stopped when dropped.
struct Launched(Child);

impl Drop for Launched {
    fn drop(&mut self) {
        if let Ok(None) = self.0.try_wait() {
            stop(&mut self.0);
        }
    }
}

fn stop(child: &mut Child) {
    #[cfg(unix)]
    {
        let _ = Command::new("kill").arg(child.id().to_string()).status();
        for _ in 0..50 {
            if let Ok(Some(_)) = child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn dir_size(p: &Path) -> u64 {
    std::fs::read_dir(p)
        .map(|r| {
            r.flatten().map(|e| if e.path().is_dir() { dir_size(&e.path()) } else { e.metadata().map(|m| m.len()).unwrap_or(0) }).sum()
        })
        .unwrap_or(0)
}

/// Memory of the app's whole process tree, MB: (total, the app process itself).
#[cfg(target_os = "macos")]
fn tree_memory(pid: i32, before: &std::collections::HashSet<i32>) -> Option<(f64, f64)> {
    unsafe extern "C" {
        fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut u64) -> i32;
        fn responsibility_get_pid_responsible_for_pid(pid: i32) -> i32;
    }
    let footprint = |p: i32| -> Option<f64> {
        let mut buf = [0u64; 64];
        // rusage_info_v2: uuid (2 × u64), user, system, idle wakeups, interrupt wakeups, pageins, wired, resident,
        // phys_footprint.
        // SAFETY: `buf` is 512 bytes, larger than rusage_info_v2, and writable for the call.
        (unsafe { proc_pid_rusage(p, 2, buf.as_mut_ptr()) } == 0).then(|| buf[9] as f64 / 1e6)
    };
    let own = footprint(pid)?;
    // WebKit's helpers (WebContent, Networking, GPU) are launchd's children. macOS makes the app responsible for
    // them when it was opened from Finder; started from a terminal, the terminal is responsible for both. So: the
    // WebKit processes that appeared after the launch with the same responsible process as the app (or the app).
    // SAFETY: takes a pid by value; no pointers.
    let resp = unsafe { responsibility_get_pid_responsible_for_pid(pid) };
    let helpers: f64 = all_pids()
        .into_iter()
        .filter(|p| *p != pid && !before.contains(p))
        .filter(|&p| {
            // SAFETY: takes a pid by value; no pointers.
            let r = unsafe { responsibility_get_pid_responsible_for_pid(p) };
            (r == pid || r == resp) && pid_path(p).contains("com.apple.WebKit")
        })
        .filter_map(footprint)
        .sum();
    Some((own + helpers, own))
}

#[cfg(target_os = "macos")]
fn all_pids() -> Vec<i32> {
    unsafe extern "C" {
        fn proc_listallpids(buffer: *mut i32, buffersize: i32) -> i32;
    }
    let mut pids = vec![0i32; 16384];
    // SAFETY: `pids` is writable for the byte size passed.
    let n = unsafe { proc_listallpids(pids.as_mut_ptr(), (pids.len() * 4) as i32) }.max(0) as usize;
    pids.truncate(n.min(pids.len()));
    pids.retain(|p| *p > 0);
    pids
}

#[cfg(not(target_os = "macos"))]
fn all_pids() -> Vec<i32> {
    vec![]
}

#[cfg(target_os = "macos")]
fn pid_path(pid: i32) -> String {
    unsafe extern "C" {
        fn proc_pidpath(pid: i32, buffer: *mut u8, buffersize: u32) -> i32;
    }
    let mut buf = vec![0u8; 4096];
    // SAFETY: `buf` is writable for the length passed.
    let n = unsafe { proc_pidpath(pid, buf.as_mut_ptr(), buf.len() as u32) }.max(0) as usize;
    String::from_utf8_lossy(&buf[..n.min(buf.len())]).into_owned()
}

#[cfg(windows)]
fn tree_memory(pid: i32, _before: &std::collections::HashSet<i32>) -> Option<(f64, f64)> {
    // Private bytes of Shotseer.exe and every descendant (msedgewebview2.exe processes).
    let out = output(Command::new("powershell").args([
        "-NoProfile",
        "-Command",
        "Get-CimInstance Win32_Process | ForEach-Object { \"$($_.ProcessId) $($_.ParentProcessId) $($_.PrivatePageCount)\" }",
    ]))
    .ok()?;
    let rows: Vec<(i32, i32, f64)> = out
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next()?.parse::<f64>().ok()? / 1e6))
        })
        .collect();
    let mut tree = vec![pid];
    let mut i = 0;
    while i < tree.len() {
        let p = tree[i];
        tree.extend(rows.iter().filter(|r| r.1 == p && !tree.contains(&r.0)).map(|r| r.0).collect::<Vec<_>>());
        i += 1;
    }
    let own = rows.iter().find(|r| r.0 == pid)?.2;
    Some((rows.iter().filter(|r| tree.contains(&r.0)).map(|r| r.2).sum(), own))
}

#[cfg(not(any(target_os = "macos", windows)))]
fn tree_memory(_pid: i32, _before: &std::collections::HashSet<i32>) -> Option<(f64, f64)> {
    None
}

fn pct(xs: &[f64], p: f64) -> Option<f64> {
    let mut s = xs.to_vec();
    s.sort_by(f64::total_cmp);
    (!s.is_empty()).then(|| s[((p * s.len() as f64) as usize).min(s.len() - 1)])
}

/// The T-numbers one run's trace gives.
fn run_metrics(script: &str, launched: f64, marks: &[Mark], samples: &[Sample], thumbs_mb: f64, cull_mb: f64) -> BTreeMap<String, f64> {
    let first = |n: &str| marks.iter().find(|m| m.name == n);
    let all = |n: &str| -> Vec<&Mark> { marks.iter().filter(|m| m.name == n).collect() };
    let mem_between = |a: Option<&Mark>, b: Option<&Mark>| -> Vec<f64> {
        let (a, b) = (a.map_or(f64::MIN, |m| m.t), b.map_or(f64::MAX, |m| m.t));
        samples.iter().filter(|s| s.0 >= a && s.0 <= b).map(|s| s.1).collect()
    };
    let mut m = BTreeMap::new();
    let mut put = |k: &str, v: Option<f64>| {
        if let Some(v) = v.filter(|v| v.is_finite()) {
            m.insert(k.to_string(), v);
        }
    };
    put("T21_start_ms", first("booted").map(|b| b.t - launched));
    put("app_mounted_ms", first("app_mounted").map(|b| b.t - launched));
    put("mem_peak_mb", samples.iter().map(|s| s.1).reduce(f64::max));
    put("mem_app_process_peak_mb", samples.iter().map(|s| s.2).reduce(f64::max));
    if script == "card" {
        // Steady state: the last 7 s of the idle window.
        let idle: Vec<f64> = first("idle_end")
            .map(|e| samples.iter().filter(|s| s.0 >= e.t - 7000.0 && s.0 <= e.t).map(|s| s.1).collect())
            .unwrap_or_default();
        put("T15_mem_idle_mb", pct(&idle, 0.5));
        let listed = first("card_listed");
        put("T1_card_listed_ms", listed.zip(first("card_inserted")).map(|(l, i)| l.t - i.t));
        if let Some(l) = listed {
            let thumbs: Vec<&Mark> = all("thumb_loaded").into_iter().filter(|t| t.t >= l.t && t.num("w") == Some(400.0)).collect();
            put("T2_first_thumb_ms", thumbs.first().map(|t| t.t - l.t));
            put("T3_viewport_ms", first("viewport_filled").map(|v| v.t - l.t));
            put("preview_ms", first("preview_ready").map(|v| v.t - l.t));
            if let Some(g) = first("grid_paged") {
                // Only a grid paged to its end is "fully thumbnailed"; the throughput counts either way.
                put("T4_grid_ms", (g.num("complete") == Some(1.0)).then_some(g.t - l.t));
                put("T4_grid_complete", g.num("complete"));
                let n = thumbs.iter().filter(|t| t.t <= g.t).count() as f64;
                let t0 = thumbs.first().map_or(l.t, |t| t.t);
                put("T4_thumbs_per_s", (g.t > t0).then(|| n / ((g.t - t0) / 1e3)));
            }
            put("mem_card_peak_mb", mem_between(Some(l), first("script_done")).into_iter().reduce(f64::max));
        }
    } else {
        let open = first("day_open");
        put("T8_day_interactive_ms", open.zip(first("day_interactive")).map(|(o, i)| i.t - o.t));
        put("day_viewport_ms", open.zip(first("day_viewport")).map(|(o, i)| i.t - o.t));
        put("day_cull_ms", open.zip(first("day_culled")).map(|(o, i)| i.t - o.t));
        put("T8_mark_p95_ms", first("flag_marks").and_then(|f| f.num("p95")));
        put("T8_mark_p50_ms", first("flag_marks").and_then(|f| f.num("p50")));
        put("T6_loupe_cold_ms", first("loupe_first").and_then(|f| f.num("ms")));
        put("T6_loupe_next_p95_ms", first("loupe_next_summary").and_then(|f| f.num("p95")));
        put("T6_loupe_next_p50_ms", first("loupe_next_summary").and_then(|f| f.num("p50")));
        put("T6_loupe_prev_p95_ms", first("loupe_prev_summary").and_then(|f| f.num("p95")));
        let zooms: Vec<f64> = all("zoom").into_iter().filter(|z| z.num("ok") == Some(1.0)).filter_map(|z| z.num("ms")).collect();
        put("T7_zoom_p95_ms", pct(&zooms, 0.95));
        // Frames only count when the screen drew them (a locked screen draws none: the driver times out instead).
        let drawn = first("scroll").is_some_and(|s| s.num("stalls") == Some(0.0));
        put("scroll_stalls", first("scroll").and_then(|s| s.num("stalls")));
        put("T9_scroll_janky_pct", first("scroll").filter(|_| drawn).and_then(|s| s.num("over_16_7")).map(|v| v * 100.0));
        put("scroll_frame_median_ms", first("scroll").and_then(|s| s.num("median")));
        put("T16_mem_day_peak_mb", mem_between(open, first("scroll")).into_iter().reduce(f64::max));
        if first("browse_done").is_some() {
            put("T17_mem_browse_peak_mb", samples.iter().map(|s| s.1).reduce(f64::max));
        }
        put("T19_thumb_cache_mb", Some(thumbs_mb));
        put("T19_cull_cache_mb", Some(cull_mb));
    }
    m
}

// ---------- metrics, budgets, report ----------

/// Every T-number of this run: the median over the app runs (with min/max), and the benches' figures.
fn metrics(benches: &Map<String, Value>, app_runs: &[Value], o: &Opts) -> BTreeMap<String, Value> {
    let mut out: BTreeMap<String, Value> = BTreeMap::new();
    let mut by: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    for r in app_runs {
        if let Some(m) = r["metrics"].as_object() {
            for (k, v) in m {
                if let Some(v) = v.as_f64() {
                    by.entry(k.clone()).or_default().push(v);
                }
            }
        }
    }
    for (k, v) in by {
        let key = if o.size == "50k" && k == "T17_mem_browse_peak_mb" { "T18_mem_browse_peak_mb".to_string() } else { k };
        out.insert(key, json!({ "value": pct(&v, 0.5), "min": pct(&v, 0.0), "max": pct(&v, 1.0), "n": v.len() }));
    }
    let one = |v: Option<f64>| v.filter(|v| v.is_finite()).map(|v| json!({ "value": v, "n": 1 }));
    let mut put = |k: &str, v: Option<Value>| {
        if let Some(v) = v {
            out.insert(k.into(), v);
        }
    };
    if let Some(c) = benches.get("cull") {
        put("T10_cull_ms_per_shot", one(c["classical"]["all_cores_ms_per_shot"].as_f64()));
        put("T10_cull_one_p95_ms", one(c["classical"]["one_ms"]["p95"].as_f64()));
        // With faces where the machine has them; otherwise the classical part only (noted in the verdict).
        let faces = c["faces"]["s_per_1000"].as_f64();
        put("T11_cull_s_per_1000", one(faces.or(c["classical"]["s_per_1000"].as_f64())));
        put("T12_faces_ms_per_shot", one(c["faces"]["ms_per_shot"].as_f64()));
    }
    if let Some(b) = benches.get("bench").and_then(|b| b["results"].as_array()) {
        let find = |item: &str| b.iter().find(|r| r["item"] == item);
        put("T13_ai_per_s", one(find("AI embed (pipelined) /s").and_then(|r| r["value"].as_f64())));
        put("thumb400_per_s", one(find("thumbnail 400").and_then(|r| r["per_s"].as_f64())));
        put("thumb400_p95_ms", one(find("thumbnail 400").and_then(|r| r["ms"]["p95"].as_f64())));
        put("cull_measure_p95_ms", one(find("cull measure").and_then(|r| r["ms"]["p95"].as_f64())));
    }
    if let Some(s) = benches.get("search") {
        put("T14_search_p95_ms", one(s["ms"]["p95"].as_f64()));
        put("T14_search_spike_mb", one(s["spike_mb"].as_f64()));
    }
    if let Some(i) = benches.get("ingest") {
        let mbs = |m: &str| i[m]["mb_s"].as_f64();
        if let Some(raw) = mbs("raw") {
            put("T5_reader_mb_s", one(Some(raw)));
            put("T5_copy_ratio", one(mbs("copy").map(|c| c / raw)));
            put("T5_verify_ratio", one(mbs("verify").map(|c| c / raw)));
            put("T5_backup_cost", one(mbs("verify").zip(mbs("backup")).map(|(v, b)| 1.0 - b / v)));
        }
    }
    if let Some(v) = benches.get("video") {
        let ms: Vec<f64> = v["ms"].as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
        if let Some(med) = pct(&ms, 0.5) {
            put("T20_video_frame_ms", Some(json!({ "value": med, "min": pct(&ms, 0.0), "max": pct(&ms, 1.0), "n": ms.len() })));
        }
    }
    out
}

/// A budget from budgets.toml: lower is better (`max`) or higher is better (`min`), per OS where they differ.
#[derive(Debug, Default, Clone)]
struct Budget {
    id: String,
    what: String,
    metric: String,
    max: Option<f64>,
    min: Option<f64>,
    unit: String,
}

/// docs/research/perf/budgets.toml: `[T2]` sections of `key = value` (numbers or "strings"); `max_macos` /
/// `max_windows` (and `min_…`) override `max` / `min` on that OS.
fn budgets() -> Result<Vec<Budget>> {
    let text = std::fs::read_to_string(root().join("docs/research/perf/budgets.toml"))?;
    let os = if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(windows) {
        "windows"
    } else {
        "linux"
    };
    let mut out: Vec<Budget> = vec![];
    for line in text.lines().map(|l| l.split('#').next().unwrap_or("").trim()).filter(|l| !l.is_empty()) {
        if let Some(id) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            out.push(Budget { id: id.trim().to_string(), ..Default::default() });
            continue;
        }
        let (Some(b), Some((k, v))) = (out.last_mut(), line.split_once('=')) else { continue };
        let (k, v) = (k.trim(), v.trim().trim_matches('"').to_string());
        let n = v.parse::<f64>().ok();
        match k {
            "what" => b.what = v,
            "metric" => b.metric = v,
            "unit" => b.unit = v,
            "max" if b.max.is_none() => b.max = n,
            "min" if b.min.is_none() => b.min = n,
            _ if k == format!("max_{os}") => b.max = n,
            _ if k == format!("min_{os}") => b.min = n,
            _ => {}
        }
    }
    Ok(out)
}

/// Each budget against this run: met / missed (within slack) / over (fails --check) / not measured.
fn judge(metrics: &BTreeMap<String, Value>, budgets: &[Budget]) -> (Vec<Value>, Vec<String>) {
    let mut failed = vec![];
    let v = budgets
        .iter()
        .map(|b| {
            let value = metrics.get(&b.metric).and_then(|m| m["value"].as_f64());
            let status = match value {
                None => "not measured",
                Some(v) => {
                    let ok = b.max.is_none_or(|m| v <= m) && b.min.is_none_or(|m| v >= m);
                    let fail = b.max.is_some_and(|m| v > m * (1.0 + SLACK)) || b.min.is_some_and(|m| v < m * (1.0 - SLACK));
                    if fail {
                        failed.push(format!("{} {} = {}", b.id, b.metric, fmt(v)));
                    }
                    if ok { "met" } else if fail { "over" } else { "missed (within 15%)" }
                }
            };
            json!({ "id": b.id, "what": b.what, "metric": b.metric, "value": value, "max": b.max, "min": b.min, "unit": b.unit, "status": status })
        })
        .collect();
    (v, failed)
}

fn fmt(v: f64) -> String {
    if v.abs() >= 100.0 {
        format!("{v:.0}")
    } else if v.abs() >= 10.0 {
        format!("{v:.1}")
    } else {
        format!("{v:.2}")
    }
}

fn print_table(verdicts: &[Value]) {
    eprintln!("\n{:<5} {:<48} {:>10} {:>10}  status", "id", "metric", "value", "budget");
    for v in verdicts {
        let budget = match (v["max"].as_f64(), v["min"].as_f64()) {
            (Some(m), _) => format!("≤ {}", fmt(m)),
            (_, Some(m)) => format!("≥ {}", fmt(m)),
            _ => String::new(),
        };
        let val = v["value"].as_f64().map(fmt).unwrap_or_else(|| "–".into());
        eprintln!(
            "{:<5} {:<48} {:>10} {:>10}  {}",
            v["id"].as_str().unwrap_or(""),
            v["what"].as_str().unwrap_or(""),
            val,
            budget,
            v["status"].as_str().unwrap_or("")
        );
    }
}

/// One summary row per run in docs/research/perf/README.md (under the "Runs" table).
fn readme_row(result: &Value, file: &Path) -> Result<()> {
    let readme = root().join("docs/research/perf/README.md");
    let mut text = std::fs::read_to_string(&readme).context("docs/research/perf/README.md")?;
    let vs = result["verdicts"].as_array().cloned().unwrap_or_default();
    let count = |s: &str| vs.iter().filter(|v| v["status"].as_str().is_some_and(|x| x.starts_with(s))).count();
    let missed: Vec<String> = vs
        .iter()
        .filter(|v| v["status"].as_str().is_some_and(|s| s == "over" || s.starts_with("missed")))
        .map(|v| {
            format!(
                "{} {} {}",
                v["id"].as_str().unwrap_or(""),
                v["value"].as_f64().map(fmt).unwrap_or_default(),
                v["unit"].as_str().unwrap_or("")
            )
        })
        .collect();
    let rel = file.strip_prefix(root().join("docs/research/perf")).unwrap_or(file).display().to_string();
    let row = format!(
        "| {} | {} | {}{} | {} | {} | {} | {} | {} | [json]({rel}) |\n",
        result["date"].as_str().unwrap_or(""),
        result["host"].as_str().unwrap_or(""),
        result["commit"].as_str().unwrap_or(""),
        if result["dirty"].as_bool() == Some(true) { "+" } else { "" },
        result["size"].as_str().unwrap_or(""),
        count("met"),
        count("over") + count("missed"),
        count("not measured"),
        if missed.is_empty() { "–".into() } else { missed.join("; ") },
    );
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&row);
    std::fs::write(readme, text)?;
    Ok(())
}
