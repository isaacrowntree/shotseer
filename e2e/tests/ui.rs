//! Drives the real `Siftshot.exe` on Windows through tauri-driver + Edge WebDriver.
//!
//! Runs from WSL (mirrored networking) or Windows. Off by default:
//!     SIFTSHOT_E2E=1 cargo test -p siftshot-e2e -- --nocapture
//!
//! Setup it expects (see e2e/README.md):
//!   <dir>/Siftshot.exe, <dir>/drivers/{tauri-driver,msedgedriver}.exe,
//!   <dir>/card/ = a small Sony card (the test mounts it as S: with `subst` and removes it after).
//! Everything it writes goes to <dir>/run/ (settings + libraries) — never your real folders.

use fantoccini::{Client, ClientBuilder, Locator};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

/// `%TEMP%\siftshot-e2e` on the Windows side (override with SIFTSHOT_E2E_WINDIR).
fn win_dir() -> String {
    if let Ok(d) = std::env::var("SIFTSHOT_E2E_WINDIR") {
        return d;
    }
    let out = Command::new(if cfg!(windows) { "cmd" } else { "cmd.exe" })
        .args(["/c", "echo %TEMP%"])
        .current_dir(if cfg!(windows) { "." } else { "/mnt/c" })
        .output()
        .expect("query %TEMP%");
    format!(r"{}\siftshot-e2e", String::from_utf8_lossy(&out.stdout).trim())
}
/// Same folder as seen from this process (WSL path when running under Linux).
fn local(p: &str) -> PathBuf {
    if cfg!(windows) {
        return PathBuf::from(p);
    }
    let out = Command::new("wslpath").arg("-u").arg(p).output().expect("wslpath");
    PathBuf::from(String::from_utf8_lossy(&out.stdout).trim())
}

fn cmd(args: &[&str]) -> std::process::Output {
    Command::new(if cfg!(windows) { "cmd" } else { "cmd.exe" }).arg("/c").args(args).output().expect("cmd")
}

/// The drive letter the test card is mounted on: the first one not in use, chosen once. Only a
/// mapping this test made is ever removed (never a drive or `subst` of the user's).
static CARD: std::sync::OnceLock<String> = std::sync::OnceLock::new();
fn card_letter() -> &'static str {
    CARD.get_or_init(|| {
        ["S", "T", "U", "V", "W", "Q", "R", "P"]
            .iter()
            .map(|l| format!("{l}:"))
            .find(|l| String::from_utf8_lossy(&cmd(&[&format!(r"if exist {l}\ (echo used) else (echo free)")]).stdout).contains("free"))
            .expect("a free drive letter for the test card")
    })
}
static MOUNTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn mount_card(dir: &str) {
    let l = card_letter();
    let o = cmd(&["subst", l, dir]);
    assert!(o.status.success(), "subst {l} {dir}: {}", String::from_utf8_lossy(&o.stdout));
    MOUNTED.store(true, std::sync::atomic::Ordering::SeqCst);
}
fn unmount_card() {
    if MOUNTED.swap(false, std::sync::atomic::Ordering::SeqCst) {
        let _ = cmd(&["subst", card_letter(), "/D"]);
    }
}

struct Driver(Child);
impl Drop for Driver {
    fn drop(&mut self) {
        unmount_card(); // never leave a fake "Sony card" mounted

        let _ = self.0.kill();
        // Only processes started from the test folder: never the user's own Siftshot.
        let script = format!(
            "Get-CimInstance Win32_Process | Where-Object {{ $_.ExecutablePath -like '{}\\*' }} | ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force }}",
            win_dir()
        );
        let _ =
            Command::new(if cfg!(windows) { "powershell" } else { "powershell.exe" }).args(["-NoProfile", "-Command", &script]).output();
    }
}

async fn js(c: &Client, script: &str) -> Value {
    c.execute(script, vec![]).await.unwrap_or(Value::Null)
}

/// Poll a JS expression until `ok` accepts its value.
async fn wait_js(c: &Client, expr: &str, secs: u64, ok: impl Fn(&Value) -> bool) -> Value {
    let start = Instant::now();
    loop {
        let v = js(c, &format!("return ({expr});")).await;
        if ok(&v) {
            return v;
        }
        if start.elapsed() > Duration::from_secs(secs) {
            let errs = js(c, "return window.__siftshotErrors").await;
            panic!("timed out waiting for `{expr}` (last: {v}); frontend errors: {errs}");
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// Poll a condition on disk (or anywhere) until it holds.
async fn wait_for(secs: u64, ok: impl Fn() -> bool) {
    let start = Instant::now();
    while !ok() {
        assert!(start.elapsed() < Duration::from_secs(secs), "timed out waiting for a condition");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

async fn click(c: &Client, css: &str) {
    c.find(Locator::Css(css)).await.unwrap_or_else(|e| panic!("find {css}: {e}")).click().await.unwrap();
}

async fn shot(c: &Client, dir: &Path, name: &str) {
    // Every screen: no stray "null"/"undefined"/"NaN" text.
    let bad = js(c, "return [...document.querySelectorAll('body *:not(script):not(style)')].filter(e => e.offsetParent !== null || e.tagName === 'DIALOG').flatMap(e => [...e.childNodes]).filter(n => n.nodeType === 3 && /\\b(null|undefined|NaN)\\b/.test(n.textContent)).map(n => n.textContent)").await;
    assert_eq!(bad, json!([]), "stray placeholder text on {name}");
    let png = c.screenshot().await.unwrap();
    std::fs::write(dir.join(format!("{name}.png")), png).unwrap();
}

fn walk_files(root: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    if let Ok(rd) = std::fs::read_dir(root) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() { out.extend(walk_files(&p)) } else { out.push(p) }
        }
    }
    out
}

/// Read a file's metadata with the siftshot CLI built for this host.
fn siftshot_meta(p: &Path) -> String {
    // Built for this host by `cargo xtask e2e` (as siftshot-cli: never confused with Siftshot.exe).
    let wd = win_dir();
    let exe = local(&format!(r"{wd}\siftshot-cli{}", if cfg!(windows) { ".exe" } else { "" }));
    let o = Command::new(exe).arg("info").arg(p).output().expect("siftshot info");
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn count_files(root: &Path) -> usize {
    fn walk(p: &Path, n: &mut usize) {
        if let Ok(rd) = std::fs::read_dir(p) {
            for e in rd.flatten() {
                let path = e.path();
                if e.file_name() == ".siftshot" {
                    continue;
                }
                if path.is_dir() { walk(&path, n) } else { *n += 1 }
            }
        }
    }
    let mut n = 0;
    walk(root, &mut n);
    n
}

#[tokio::test]
async fn first_run_import_and_browse() {
    if std::env::var("SIFTSHOT_E2E").is_err() {
        eprintln!("skipped: set SIFTSHOT_E2E=1 to drive the Windows app");
        return;
    }
    let wd = win_dir();
    let run_w = format!(r"{wd}\run");
    let run = local(&run_w);
    let _ = std::fs::remove_dir_all(&run);
    std::fs::create_dir_all(run.join("shots")).unwrap();
    let shots = run.join("shots");

    // Fresh, isolated state: no settings file → first-run sheet; only the test card is seen.
    let env = [
        ("SIFTSHOT_CONFIG", format!(r"{run_w}\settings.json")),
        ("SIFTSHOT_CARD_ROOTS", format!(r"{}\", card_letter())),
        ("SIFTSHOT_DEFAULT_PHOTOS", format!(r"{run_w}\Photos")),
        ("SIFTSHOT_DEFAULT_VIDEOS", format!(r"{run_w}\Videos")),
        ("SIFTSHOT_DEFAULT_PHOTOS_BACKUP", format!(r"{run_w}\Backup\Photos")),
        ("SIFTSHOT_DUMP_ROOTS", format!(r"{run_w}\Old")),
        ("SIFTSHOT_TEST_INSTANCE", "1".to_string()),
    ];
    // An old camera dump for the Tidy-up flow: two shots, one with an .xmp edit, plus a Lightroom export.
    let old = run.join("Old").join("1001MSDCF");
    std::fs::create_dir_all(old.join("Export")).unwrap();
    let card_dir = local(&format!(r"{wd}\card\DCIM\100MSDCF"));
    let mut arws: Vec<PathBuf> =
        std::fs::read_dir(&card_dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "ARW")).collect();
    arws.sort();
    for a in arws.iter().rev().take(2) {
        // Renamed so they are new to the library (different names, same content would be duplicates).
        // Extra bytes make them new to the library (identical content would be a duplicate).
        let mut bytes = std::fs::read(a).unwrap();
        bytes.extend(b"old-dump");
        std::fs::write(old.join(format!("OLD_{}", a.file_name().unwrap().to_string_lossy())), bytes).unwrap();
    }
    std::fs::write(
        old.join(format!("OLD_{}", arws.last().unwrap().with_extension("xmp").file_name().unwrap().to_string_lossy())),
        b"<x:xmpmeta/>",
    )
    .unwrap();
    // Mount the fixture card as S: (removed again when the test ends).
    mount_card(&format!(r"{wd}\card"));
    let mut cmd = Command::new(local(&format!(r"{wd}\drivers\tauri-driver.exe")));
    cmd.args(["--native-driver", &format!(r"{wd}\drivers\msedgedriver.exe")]);
    let mut wslenv = std::env::var("WSLENV").unwrap_or_default();
    for (k, v) in &env {
        cmd.env(k, v);
        wslenv.push_str(&format!(":{k}"));
    }
    cmd.env("WSLENV", wslenv.trim_start_matches(':'));
    let _driver = Driver(cmd.spawn().expect("start tauri-driver"));

    let mut caps = serde_json::Map::new();
    caps.insert("tauri:options".into(), json!({ "application": format!(r"{wd}\Siftshot.exe") }));
    // The driver takes a moment to listen (longer on a cold start): retry for up to 30 s.
    let mut c = None;
    for _ in 0..60 {
        match ClientBuilder::rustls().unwrap().capabilities(caps.clone()).connect("http://127.0.0.1:4444").await {
            Ok(x) => {
                c = Some(x);
                break;
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(500)).await,
        }
    }
    let c = c.expect("connect to tauri-driver");

    // 1. First run: the preset sheet opens with sane defaults filled in.
    wait_js(&c, "document.querySelector('#settings')?.open", 20, |v| v == &json!(true)).await;
    let title = wait_js(&c, "document.querySelector('#settings h1')?.textContent", 5, Value::is_string).await;
    assert_eq!(title, json!("Set up Siftshot"));
    let dests = js(&c, "return [...document.querySelectorAll('#settings .path bdi')].map(e => e.textContent)").await;
    assert_eq!(
        dests,
        json!([format!(r"{run_w}\Photos"), format!(r"{run_w}\Backup\Photos"), format!(r"{run_w}\Videos")]),
        "photo destination, photo backup, video destination"
    );
    shot(&c, &shots, "01-first-run").await;
    click(&c, "#settings button[value=save]").await;
    wait_js(&c, "!document.querySelector('#settings')?.open", 5, |v| v == &json!(true)).await;
    let settings_file = run.join("settings.json");
    let t0 = Instant::now();
    while !settings_file.exists() && t0.elapsed() < Duration::from_secs(10) {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&settings_file).expect("settings saved")).unwrap();
    assert_eq!(saved["photos"]["dest"], json!(format!(r"{run_w}\Photos")));

    // 2. The test card opens in the import view with everything new.
    wait_js(&c, "document.querySelector('#main .toolbar h1')?.textContent", 20, |v| v == &json!(format!("Sony card {}", card_letter())))
        .await;
    let label =
        wait_js(&c, "document.querySelector('#import-btn')?.textContent", 60, |v| v.as_str().is_some_and(|s| s.starts_with("Import ")))
            .await;
    println!("import button: {label}");
    let meta = js(&c, "return document.querySelector('#main .toolbar .meta')?.textContent").await;
    assert_eq!(meta, json!("19 shots · 19 new"), "16 RAW+JPEG pairs + 3 clips");
    // Everything on the card is new: every photo, plus each clip and its XML (not the THMBNL thumbnails).
    let card_root = local(&format!(r"{wd}\card"));
    let to_import: Vec<PathBuf> = walk_files(&card_root)
        .into_iter()
        .filter(|p| !p.components().any(|c| c.as_os_str() == "THMBNL"))
        .filter(|p| p.extension().is_some_and(|e| ["arw", "jpg", "mp4", "xml"].contains(&e.to_string_lossy().to_lowercase().as_str())))
        .collect();
    let bytes: u64 = to_import.iter().map(|p| std::fs::metadata(p).unwrap().len()).sum();
    let size =
        if bytes >= 1_000_000_000 { format!("{:.1} GB", bytes as f64 / 1e9) } else { format!("{} MB", (bytes as f64 / 1e6).round()) };
    assert_eq!(label, json!(format!("Import {} files · {size}", to_import.len())));

    // Untick one photo (a RAW+JPEG pair): totals drop by two files.
    click(&c, "section.day:nth-of-type(2) .tile .pick").await;
    wait_js(&c, "document.querySelector('#import-btn').textContent", 5, |v| v.as_str().is_some_and(|s| s.starts_with("Import 36 files")))
        .await;
    // Name the first photo day's shoot.
    let day = js(&c, "return document.querySelector('section.day:nth-of-type(2) .shoot-name').id.slice(5)").await;
    let day = day.as_str().unwrap().to_string();
    c.find(Locator::Css("section.day:nth-of-type(2) .shoot-name")).await.unwrap().send_keys("Fiesta del Sol").await.unwrap();
    let chip = js(&c, "return document.querySelector('section.day:nth-of-type(2) .chip-path').textContent").await;
    assert!(chip.as_str().unwrap().ends_with(&format!("{day} Fiesta del Sol")), "chip previews the folder name: {chip}");
    js(&c, "document.querySelector('#main').scrollTo(0, 1e9); return 1").await;
    wait_js(&c, "[...document.querySelectorAll('.tile img')].filter(i => i.complete && i.naturalWidth > 0).length", 30, |v| {
        v.as_u64().unwrap_or(0) >= 19
    })
    .await;
    js(&c, "document.querySelector('#main').scrollTo(0, 0); return 1").await;
    shot(&c, &shots, "02-import").await;

    // 3. Confirm, import, and check the files on disk.
    click(&c, "#import-btn").await;
    wait_js(&c, "document.querySelector('#confirm')?.open", 5, |v| v == &json!(true)).await;
    shot(&c, &shots, "03-confirm").await;
    click(&c, "#confirm button[value=go]").await;
    // Catch the progress panel if the copy is still running.
    if js(&c, "return !!document.querySelector('#ins-foot .progress')").await == json!(true) {
        shot(&c, &shots, "03b-importing").await;
    }
    let done = wait_js(&c, "document.querySelector('#ins-foot .summary .big')?.textContent", 120, Value::is_string).await;
    shot(&c, &shots, "04-done").await;
    assert!(done.as_str().unwrap().starts_with("36"), "36 files: 30 photos + 3 clips + 3 XML, got {done}");
    let hint = js(&c, "return document.querySelector('#ins-foot .summary .hint').textContent").await;
    assert!(hint.as_str().unwrap().contains("checksums verified") && hint.as_str().unwrap().contains("30 backed up"), "{hint}");
    assert_eq!(count_files(&run.join("Photos")), 30);
    assert_eq!(count_files(&run.join("Backup").join("Photos")), 30, "backup mirrors the photos");
    assert_eq!(count_files(&run.join("Videos")), 6);
    let year = &day[..4];
    assert!(run.join("Photos").join(year).join(format!("{day} Fiesta del Sol")).is_dir(), "named shoot folder");
    assert!(run.join("Backup").join("Photos").join(year).join(format!("{day} Fiesta del Sol")).is_dir(), "backup mirrors the name");

    // 4. Idempotent: the same card now has nothing new.
    // Only the unticked shot is still new.
    wait_js(&c, "document.querySelector('#main .toolbar .meta')?.textContent", 30, |v| v == &json!("19 shots · 1 new")).await;

    // 5. Library: day cards → a day → the viewer with camera details.
    click(&c, "#libraries li:first-child button").await;
    wait_js(&c, "document.querySelectorAll('.day-card').length", 20, |v| v.as_u64().unwrap_or(0) > 0).await;
    wait_js(&c, "[...document.querySelectorAll('.day-card img')].every(i => i.complete)", 30, |v| v == &json!(true)).await;
    shot(&c, &shots, "05-library").await;
    click(&c, ".day-card:last-of-type").await;
    // Culling runs on open; then show every frame of every burst (S) for the keyboard checks.
    wait_js(&c, "!document.querySelector('#main .toolbar').textContent.includes('Analysing')", 30, |v| v == &json!(true)).await;
    js(&c, "document.dispatchEvent(new KeyboardEvent('keydown', {key: 's'})); return 1").await;
    wait_js(&c, "document.querySelectorAll('.tile img.loaded').length", 20, |v| v.as_u64().unwrap_or(0) >= 7).await;
    // P flags a pick (saved with the library), U clears it.
    js(&c, "document.querySelector('.tile').focus(); document.dispatchEvent(new KeyboardEvent('keydown', {key: 'p'})); return 1").await;
    wait_js(&c, "document.querySelector('.tile').classList.contains('flag-pick')", 5, |v| v == &json!(true)).await;
    let flags = std::fs::read_to_string(run.join("Photos").join(".siftshot").join("flags.json")).unwrap_or_default();
    assert!(flags.contains("\"pick\""), "pick saved with the library: {flags}");
    js(&c, "document.dispatchEvent(new KeyboardEvent('keydown', {key: 'u'})); return 1").await;
    wait_js(&c, "document.querySelector('.tile').classList.contains('flag-pick')", 5, |v| v == &json!(false)).await;
    // Lightroom's keys: 3 stars, 7 a yellow label (both saved with the library), Ctrl+Z takes the label back.
    let key = |k: &str, code: &str, ctrl: bool| {
        format!(
            "document.dispatchEvent(new KeyboardEvent('keydown', {{key: '{k}', code: '{code}', ctrlKey: {ctrl}, bubbles: true}})); return 1"
        )
    };
    js(&c, &key("3", "Digit3", false)).await;
    wait_js(&c, "document.querySelector('.tile .badge.stars')?.textContent", 5, |v| v == &json!("★★★")).await;
    js(&c, &key("7", "Digit7", false)).await;
    wait_js(&c, "!!document.querySelector('.tile .badge.label')", 5, |v| v == &json!(true)).await;
    let state = run.join("Photos").join(".siftshot");
    let saved = |f: &str| std::fs::read_to_string(state.join(f)).unwrap_or_default();
    wait_for(5, || saved("ratings.json").contains(": 3") && saved("labels.json").contains("Yellow")).await;
    js(&c, &key("z", "KeyZ", true)).await;
    wait_js(&c, "!!document.querySelector('.tile .badge.label')", 5, |v| v == &json!(false)).await;
    wait_for(5, || !saved("labels.json").contains("Yellow")).await;
    js(&c, &key("0", "Digit0", false)).await;
    wait_js(&c, "!!document.querySelector('.tile .badge.stars')", 5, |v| v == &json!(false)).await;
    // Ctrl+/ lists every shortcut (from the same table); Esc closes it.
    js(&c, &key("/", "Slash", true)).await;
    let help = wait_js(&c, "document.querySelector('#shortcuts')?.textContent", 5, Value::is_string).await;
    assert!(help.as_str().unwrap().contains("Set the star rating") && help.as_str().unwrap().contains("Colour label"), "{help}");
    js(&c, &key("Escape", "Escape", false)).await;
    wait_js(&c, "!!document.querySelector('#shortcuts')", 5, |v| v == &json!(false)).await;
    let title = js(&c, "return document.querySelector('#main .toolbar h1').textContent").await;
    assert!(title.as_str().unwrap().contains("November"), "day title is a readable date: {title}");
    // Keyboard: arrows move focus between shots.
    js(&c, "document.querySelector('.tile').focus(); return 1").await;
    for _ in 0..2 {
        js(&c, "document.dispatchEvent(new KeyboardEvent('keydown', {key: 'ArrowRight'})); return 1").await;
    }
    let idx = js(&c, "return [...document.querySelectorAll('.tile')].indexOf(document.activeElement)").await;
    assert_eq!(idx, json!(2), "ArrowRight moves focus");
    shot(&c, &shots, "06-day").await;
    js(&c, "document.activeElement.click(); return 1").await;
    let exif =
        wait_js(&c, "document.querySelector('#viewer-exif')?.textContent", 20, |v| v.as_str().is_some_and(|s| s.contains("ILCE-7M5")))
            .await;
    println!("viewer exif: {exif}");
    tokio::time::sleep(Duration::from_millis(1500)).await; // full-size preview
    let covered = js(&c, "const a = document.querySelector('#viewer-img').getBoundingClientRect(), b = document.querySelector('#viewer-info').getBoundingClientRect(); return a.bottom > b.top + 1").await;
    assert_eq!(covered, json!(false), "viewer image covers the info bar");
    shot(&c, &shots, "07-viewer").await;
    // Loupe keeps the sidebar visible and shows a filmstrip of the day.
    let films = js(&c, "return [document.querySelectorAll('#filmstrip .film').length, document.querySelectorAll('#main .tile').length, [...document.querySelectorAll('#filmstrip .film')].findIndex(f => f.getAttribute('aria-selected') === 'true')]").await;
    assert_eq!(films[0], films[1], "filmstrip holds every shot in the day");
    assert_eq!(films[2], json!(2), "filmstrip highlights the open shot");
    let sidebar = js(&c, "const r = document.querySelector('.sidebar').getBoundingClientRect(), v = document.querySelector('#viewer').getBoundingClientRect(); return r.width > 100 && v.left >= r.right - 1").await;
    assert_eq!(sidebar, json!(true), "sidebar stays visible beside the loupe");
    click(&c, "#filmstrip .film:first-child").await;
    wait_js(&c, "document.querySelector('#viewer-title').textContent", 5, |v| v.as_str().is_some_and(|s| s.contains("1 of"))).await;
    js(&c, "document.dispatchEvent(new KeyboardEvent('keydown', {key: 'ArrowRight'})); document.dispatchEvent(new KeyboardEvent('keydown', {key: 'ArrowRight'})); return 1").await;
    wait_js(&c, "document.querySelector('#viewer-title').textContent", 5, |v| v.as_str().is_some_and(|s| s.contains("3 of"))).await;
    js(&c, "document.dispatchEvent(new KeyboardEvent('keydown', {key: 'F6'})); return 1").await;
    assert_eq!(js(&c, "return document.querySelector('#filmstrip').hidden").await, json!(true), "F6 hides the filmstrip");
    js(&c, "document.dispatchEvent(new KeyboardEvent('keydown', {key: 'F6'})); return 1").await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    shot(&c, &shots, "07a-loupe-filmstrip").await;
    // Develop: D opens the panel; exposure re-renders the preview; Export writes a JPEG with camera metadata.
    js(&c, "document.dispatchEvent(new KeyboardEvent('keydown', {key: 'd'})); return 1").await;
    wait_js(&c, "!!document.querySelector('.develop')", 10, |v| v == &json!(true)).await;
    js(&c, "const r = [...document.querySelectorAll('.develop .slider input')].find(i => i.closest('label').textContent.includes('Exposure')); r.value = '0.7'; r.dispatchEvent(new Event('input', {bubbles: true})); return 1").await;
    // Rendered on the GPU (WebGL2), not round-tripped through Rust.
    wait_js(
        &c,
        "(() => { const v = document.querySelector('#viewer-canvas'); return !!v && !v.classList.contains('under') && v.width > 0; })()",
        20,
        |v| v == &json!(true),
    )
    .await;
    shot(&c, &shots, "07c-develop").await;
    click(&c, ".develop footer .btn.primary").await;
    let exported =
        wait_js(&c, "document.querySelector('#toast')?.textContent", 60, |v| v.as_str().is_some_and(|s| s.starts_with("Exported"))).await;
    println!("develop: {exported}");
    let ex_dir = run.join("Exports");
    let jpgs: Vec<PathBuf> = walk_files(&ex_dir).into_iter().filter(|p| p.extension().is_some_and(|e| e == "jpg")).collect();
    assert!(!jpgs.is_empty(), "an export was written under {}", ex_dir.display());
    let meta = siftshot_meta(&jpgs[0]);
    assert!(meta.contains("taken: Some("), "export carries the shot time: {meta}");
    // Crop: R opens the frame; 1:1 then Done gives a square preview.
    js(&c, "document.dispatchEvent(new KeyboardEvent('keydown', {key: 'r'})); return 1").await;
    wait_js(&c, "!!document.querySelector('.overlay .frame')", 10, |v| v == &json!(true)).await;
    js(&c, "[...document.querySelectorAll('.develop .aspects button')].find(b => b.textContent === '1:1').click(); return 1").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    shot(&c, &shots, "07d-crop").await;
    // Straighten tool: Ctrl+drag along a line that runs 3° downhill to the right → Angle −3.0°.
    js(&c, "const o = document.querySelector('.overlay'), r = o.getBoundingClientRect(); const x0 = r.left + 40, y0 = r.top + r.height / 2, x1 = x0 + 300, y1 = y0 + 300 * Math.tan(3 * Math.PI / 180); const ev = (t, x, y) => o.dispatchEvent(new PointerEvent(t, {clientX: x, clientY: y, ctrlKey: true, bubbles: true, pointerId: 1})); ev('pointerdown', x0, y0); ev('pointermove', x1, y1); ev('pointerup', x1, y1); return 1").await;
    let ang = wait_js(
        &c,
        "[...document.querySelectorAll('.develop .slider')].find(l => l.textContent.includes('Angle')).querySelector('output').textContent",
        5,
        |v| v.as_str() == Some("-3.0°"),
    )
    .await;
    println!("straighten tool: {ang}");
    js(&c, "document.dispatchEvent(new KeyboardEvent('keydown', {key: 'r'})); return 1").await;
    let square = wait_js(&c, "(() => { const i = document.querySelector('#viewer-canvas'); return !document.querySelector('.overlay') && i.width > 0 ? Math.abs(i.width - i.height) : -1; })()", 20, |v| v.as_i64().is_some_and(|d| (0..=2).contains(&d))).await;
    println!("crop square diff: {square}");
    // The GPU preview matches the Rust renderer that exports use (straighten + crop + exposure).
    tokio::time::sleep(Duration::from_millis(700)).await; // let the edit save
    js(&c, "window.__parity = null; (async () => { const cv = document.querySelector('#viewer-canvas'), path = cv.dataset.path; const edit = await window.__TAURI__.core.invoke('get_edit', {path}); const url = await window.__TAURI__.core.invoke('develop_preview', {path, edit, max: 2400}); const im = new Image(); im.src = url; await im.decode(); const W = 96, H = Math.round(W * cv.height / cv.width); const shrink = (src, w, h) => { let cur = src, cw = src.width || src.naturalWidth, ch = src.height || src.naturalHeight; do { cw = Math.max(w, Math.round(cw / 2)); ch = Math.max(h, Math.round(ch / 2)); const k = document.createElement('canvas'); k.width = cw; k.height = ch; const g = k.getContext('2d'); g.imageSmoothingQuality = 'high'; g.drawImage(cur, 0, 0, cw, ch); cur = k; } while (cw > w || ch > h); return cur.getContext('2d').getImageData(0, 0, w, h).data; }; const px = (src) => shrink(src, W, H); const a = px(cv), b = px(im); let d = 0; const sg = [0, 0, 0]; for (let i = 0; i < a.length; i += 4) { for (let k = 0; k < 3; k++) { d += Math.abs(a[i+k] - b[i+k]); sg[k] += (a[i+k] - b[i+k]) / (W * H); } } window.__gpuUrl = cv.toDataURL('image/png'); window.__rustUrl = url; window.__parity = {diff: d / (W * H * 3), signed: sg.map(v => +v.toFixed(2)), angle: edit.angle, exposure: edit.exposure, gpu: [cv.width, cv.height], rust: [im.naturalWidth, im.naturalHeight]}; })().catch(e => window.__parity = {error: String(e)}); return 1").await;
    let parity = wait_js(&c, "window.__parity", 30, |v| !v.is_null()).await;
    println!("gpu vs rust: {parity}");
    if std::env::var("SIFTSHOT_E2E_DUMP").is_ok() {
        use base64::Engine as _;
        for (k, f) in [("__gpuUrl", "gpu.png"), ("__rustUrl", "rust.jpg")] {
            let u = js(&c, &format!("return window.{k}")).await;
            let b64 = u.as_str().unwrap().split(',').nth(1).unwrap();
            std::fs::write(run.join(f), base64::engine::general_purpose::STANDARD.decode(b64).unwrap()).unwrap();
        }
    }
    assert!(
        parity["diff"].as_f64().is_some_and(|d| d < 2.0)
            && parity["signed"].as_array().is_some_and(|v| v.iter().all(|x| x.as_f64().unwrap_or(9.0).abs() < 1.0))
            && parity["angle"].as_f64().is_some_and(|a| a < -2.9),
        "GPU preview matches the export renderer: {parity}"
    );
    js(&c, "document.dispatchEvent(new KeyboardEvent('keydown', {key: 'd'})); return 1").await;
    wait_js(&c, "!document.querySelector('.develop')", 5, |v| v == &json!(true)).await;

    // 100% zoom on the in-camera preview, then Esc back to fit.
    click(&c, "#viewer-img").await;
    // Full resolution: larger than the 2560 px picture the viewer fits to the screen.
    wait_js(&c, "document.querySelector('.viewer-stage.zoomed:not(.loading) img')?.naturalWidth", 30, |v| v.as_u64().unwrap_or(0) > 2560)
        .await;
    shot(&c, &shots, "07b-viewer-100").await;
    js(&c, "document.dispatchEvent(new KeyboardEvent('keydown', {key: 'Escape'})); return 1").await;
    wait_js(&c, "!!document.querySelector('#viewer') && !document.querySelector('.viewer-stage').classList.contains('zoomed')", 5, |v| {
        v == &json!(true)
    })
    .await;
    js(&c, "document.dispatchEvent(new KeyboardEvent('keydown', {key: 'Escape'})); return 1").await;
    wait_js(&c, "!document.querySelector('#viewer')", 5, |v| v == &json!(true)).await;

    let refocus = js(&c, "return [...document.querySelectorAll('.tile')].indexOf(document.activeElement)").await;
    assert_eq!(refocus, json!(2), "closing the viewer returns focus to the shot");

    // Deep link: opening a library file (Explorer menu / siftshot:// link) lands on its day, in the loupe.
    let target = js(&c, "return document.querySelector('#libraries li:first-child .sub').textContent").await;
    let photos_root = target.as_str().unwrap().to_string();
    let want = std::fs::read_dir(local(&format!(r"{photos_root}\{year}")))
        .unwrap()
        .flatten()
        .find(|e| e.file_name().to_string_lossy().contains("Fiesta"))
        .unwrap()
        .path();
    let file = std::fs::read_dir(&want)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".ARW"))
        .max()
        .unwrap();
    let win_file = format!(r"{photos_root}\{year}\{}\{file}", want.file_name().unwrap().to_string_lossy());
    js(&c, &format!("window.__TAURI__.event.emit('open-path', {}); return 1", json!(win_file))).await;
    let stem = file.trim_end_matches(".ARW").to_string();
    wait_js(&c, "!!document.querySelector('#viewer') && document.querySelector('#viewer-title').textContent", 20, |v| {
        v.as_str().is_some_and(|s| s.starts_with(&stem))
    })
    .await;
    js(&c, "document.dispatchEvent(new KeyboardEvent('keydown', {key: 'g'})); return 1").await;
    wait_js(&c, "!document.querySelector('#viewer')", 5, |v| v == &json!(true)).await;

    // Video player: an H.264 clip plays natively; Sony-style 10-bit 4:2:2 HEVC plays through the live
    // preview stream (ffmpeg → fragmented MP4 → Media Source), seeks, and shows scrub thumbnails.
    let videos: Vec<PathBuf> = walk_files(&run.join("Videos")).into_iter().filter(|p| p.extension().is_some_and(|e| e == "MP4")).collect();
    // A real card's clips (all Sony 4:2:2) only need to play; the synthetic card has one of each kind.
    let real_card = local(&format!(r"{wd}\real-card")).exists();
    let cases: Vec<(String, Option<bool>)> = if real_card {
        videos.first().map(|v| (v.file_name().unwrap().to_string_lossy().into_owned(), None)).into_iter().collect()
    } else {
        vec![("C2039.MP4".into(), Some(false)), ("C2041.MP4".into(), Some(true))]
    };
    for (clip, want_preview) in cases {
        let Some(local_clip) = videos.iter().find(|p| p.file_name().is_some_and(|n| *n == *clip)) else { panic!("{clip} imported") };
        let rel = local_clip.strip_prefix(&run).unwrap().to_string_lossy().replace('/', "\\");
        js(&c, &format!("window.__TAURI__.event.emit('open-path', {}); return 1", json!(format!(r"{run_w}\{rel}")))).await;
        wait_js(&c, "!!document.querySelector('#viewer .player video')", 20, |v| v == &json!(true)).await;
        js(&c, "const v = document.querySelector('.player video'); v.muted = true; v.play(); return 1").await;
        let t = wait_js(&c, "document.querySelector('.player video').currentTime", 40, |v| v.as_f64().unwrap_or(0.0) > 1.0).await;
        let badge = js(&c, "return !!document.querySelector('.player .badge')").await;
        println!("video {clip}: playing at {t}, preview stream: {badge}");
        if let Some(p) = want_preview {
            assert_eq!(badge, json!(p), "{clip}: native playback vs preview stream");
        }
        let preview = badge == json!(true);
        // Jump to 50% with the "5" key, as on YouTube: playback continues from there.
        js(&c, "document.querySelector('.player').dispatchEvent(new KeyboardEvent('keydown', {key: '5', bubbles: true})); return 1").await;
        wait_js(&c, "document.querySelector('.player video').currentTime", 30, |v| v.as_f64().unwrap_or(0.0) > 3.3).await;
        // Hovering the timeline shows a storyboard thumbnail and the time.
        js(&c, "const b = document.querySelector('.player .bar'), r = b.getBoundingClientRect(); b.dispatchEvent(new PointerEvent('pointermove', {clientX: r.left + r.width / 2, clientY: r.top + 5, bubbles: true})); return 1").await;
        wait_js(&c, "document.querySelector('.player .peek .when')?.textContent", 10, |v| v.as_str().is_some_and(|s| s.contains(':')))
            .await;
        wait_js(&c, "!!document.querySelector('.player .peek .thumb')", 20, |v| v == &json!(true)).await;
        shot(&c, &shots, if preview { "07f-video-preview" } else { "07e-video" }).await;
        js(&c, "document.dispatchEvent(new KeyboardEvent('keydown', {key: 'g'})); return 1").await;
        wait_js(&c, "!document.querySelector('#viewer')", 5, |v| v == &json!(true)).await;
    }

    // Local AI: search the (auto-indexed) library by tag. Needs real photos (`cargo xtask e2e <card-dir>`).
    if real_card && js(&c, "return !document.querySelector('#search').disabled").await == json!(true) {
        wait_js(&c, "!document.querySelector('.sidebar .ai')", 60, |v| v == &json!(true)).await; // indexing finished
        js(&c, "const i = document.querySelector('#search'); i.value = 'portrait'; i.dispatchEvent(new Event('input')); i.form.requestSubmit(); return 1").await;
        let n = wait_js(&c, "document.querySelector('#main .toolbar .meta')?.textContent", 30, |v| {
            v.as_str().is_some_and(|s| s.contains("tagged") || s.contains("No tag"))
        })
        .await;
        println!("search: {n}");
        assert!(n.as_str().unwrap().contains("tagged portrait"), "search finds portraits: {n}");
        wait_js(&c, "document.querySelectorAll('#main .tile').length", 10, |v| v.as_u64().unwrap_or(0) > 0).await;
        shot(&c, &shots, "08a-search").await;
    }

    // 6. Light theme renders too.
    js(&c, "document.documentElement.dataset.theme = 'light'; return 1").await;
    click(&c, "#cards li:first-child button").await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    shot(&c, &shots, "08-import-light").await;

    // Layout guards: no sideways scrolling in the panes, viewer info bar not covered.
    let overflow = js(&c, "return ['.sidebar nav', '.inspector .scroll', '.main'].map(s => document.querySelector(s)).filter(Boolean).filter(e => e.scrollWidth > e.clientWidth + 1).map(e => e.className)").await;
    assert_eq!(overflow, json!([]), "panes scroll sideways");
    let toast = js(&c, "return document.querySelector('#toast').textContent").await;
    assert!(!toast.as_str().unwrap_or("").contains("null"), "toast shows null: {toast}");

    // 7. Tidy up: the old dump is found, checked, merged into the library, then undone.
    js(&c, "document.documentElement.dataset.theme = 'dark'; return 1").await;
    wait_js(&c, "!document.querySelector('#tidy-section').hidden", 20, |v| v == &json!(true)).await;
    click(&c, "#tidy button").await;
    wait_js(&c, "document.querySelectorAll('.tidy-row').length", 10, |v| v.as_u64().unwrap_or(0) >= 1).await;
    click(&c, "#tidy-foot .btn").await; // Check what would move
    let plan = wait_js(&c, "document.querySelector('.plan-cards')?.textContent", 60, Value::is_string).await;
    println!("tidy plan: {plan}");
    shot(&c, &shots, "10-tidy-plan").await;
    click(&c, "#merge-btn").await;
    wait_js(&c, "document.querySelector('#confirm')?.open", 5, |v| v == &json!(true)).await;
    click(&c, "#confirm button[value=go]").await;
    let merged = wait_js(&c, "document.querySelector('#tidy-foot .summary .big')?.textContent", 60, Value::is_string).await;
    shot(&c, &shots, "11-tidy-done").await;
    assert!(merged.as_str().unwrap().starts_with('3'), "2 RAWs + 1 xmp merged: {merged}");
    assert!(!old.join(arws.last().unwrap().file_name().map(|n| format!("OLD_{}", n.to_string_lossy())).unwrap()).exists());
    click(&c, "#tidy-foot .btn.ghost").await; // Undo
    wait_js(&c, "document.querySelector('#toast')?.textContent", 30, |v| v.as_str().is_some_and(|s| s.contains("back"))).await;
    assert_eq!(std::fs::read_dir(&old).unwrap().flatten().filter(|e| e.path().is_file()).count(), 3, "undo put the dump back");

    // 8. Pull the card: the sidebar says so and the app returns to the library.
    unmount_card();
    wait_js(&c, "document.querySelector('#cards .nav-empty')?.textContent", 15, |v| v.is_string()).await;
    click(&c, "#libraries li:nth-child(2) button").await;
    wait_js(&c, "document.querySelectorAll('.day-card img.loaded').length", 20, |v| v.as_u64().unwrap_or(0) > 0).await;
    shot(&c, &shots, "09-videos-no-card").await;

    let errs = js(&c, "return window.__siftshotErrors").await;
    assert_eq!(errs, json!([]), "frontend errors");
    let _ = c.close().await;
    println!("screenshots: {}", shots.display());
}
