//! `cargo xtask site-shots`: the website's screenshots (site/img/*.webp and og.png) on real photographs.
//!
//! The photographs are listed in e2e/site-photos.json (Wikimedia Commons titles, authors, licences, SHA-1s):
//! they're downloaded into the Linux UI test's fixture folder (`$TMPDIR/siftshot-e2e-linux/site-photos`, kept
//! between runs, never committed), the fixture card is built from them (examples/fixture_card.rs with
//! `SIFTSHOT_FIXTURE_PHOTOS`), the UI test's site steps run (e2e/tests/ui/site.rs), and their shots become
//! the site's WebPs (cwebp) and the share card (headless Chrome over site/og.html). Credits: site/licenses.html,
//! generated from the same list (xtask/src/oss.rs).

use super::{browser, e2e_linux, root, run, which};
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The list of photographs, committed.
pub const LIST: &str = "e2e/site-photos.json";

/// The site steps, in order (e2e/tests/ui/site.rs), with the import steps they need.
const STEPS: &str = "first_run,site_import,import_preview,import_run,site_day,site_compare,site_edit,site_export,site_search,site_tether";

/// Each step's shot (`run/shots/<shot>.png`) → the site's image (`site/img/<img>.webp`).
const SHOTS: &[(&str, &str)] = &[
    ("site-import", "import"),
    ("site-day", "day"),
    ("site-compare", "cull"),
    ("site-edit", "edit"),
    ("site-export", "export"),
    ("site-search", "search"),
    ("site-tether", "tether"),
];

/// Commons asks automated clients to say what they are; nothing personal.
const AGENT: &str = "site-screenshot-fixture/1.0 (one-off download of freely licensed photos)";

pub fn shots(no_run: bool) -> Result<()> {
    let w = std::env::temp_dir().join("siftshot-e2e-linux");
    if !no_run {
        let dir = w.join("site-photos");
        download(&dir)?;
        e2e_linux(
            None,
            &[
                ("SIFTSHOT_FIXTURE_PHOTOS", "/e2e/site-photos".into()),
                ("SIFTSHOT_E2E_SITE", "1".into()),
                ("SIFTSHOT_E2E_STEPS", STEPS.into()),
            ],
        )?;
    }
    convert(&w.join("run/shots"))?;
    share_card()
}

/// The listed photographs in `dir` as `<sha1>.jpg` (only what's missing or changed is fetched), with the list.
fn download(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let list: Value = serde_json::from_slice(&std::fs::read(root().join(LIST))?).with_context(|| format!("reading {LIST}"))?;
    let photos = list["photos"].as_array().context("no photos in the list")?;
    let missing: Vec<&Value> = photos.iter().filter(|p| !sha1_ok(&dir.join(format!("{}.jpg", s(p, "sha1"))), s(p, "sha1"))).collect();
    if !missing.is_empty() {
        // One API request for every address (Commons rate-limits), then one download at a time.
        let titles: Vec<String> = missing.iter().map(|p| format!("File:{}", s(p, "file"))).collect();
        let answer = command_output(
            Command::new("curl")
                .args(["-fsS", "--get", "-A", AGENT, "https://commons.wikimedia.org/w/api.php"])
                .args(["--data-urlencode", "action=query", "--data-urlencode", "format=json", "--data-urlencode", "formatversion=2"])
                .args(["--data-urlencode", "prop=imageinfo", "--data-urlencode", "iiprop=url|sha1"])
                .arg("--data-urlencode")
                .arg(format!("titles={}", titles.join("|"))),
        )?;
        let answer: Value = serde_json::from_str(&answer).context("Commons' answer isn't JSON")?;
        let pages = answer["query"]["pages"].as_array().context("no pages in Commons' answer")?;
        for p in missing {
            let title = format!("File:{}", s(p, "file"));
            let norm = answer["query"]["normalized"]
                .as_array()
                .and_then(|n| n.iter().find(|n| n["from"] == title.as_str()))
                .map_or(title.clone(), |n| s(n, "to").to_string());
            let info = pages
                .iter()
                .find(|pg| pg["title"] == norm.as_str())
                .and_then(|pg| pg["imageinfo"].get(0))
                .with_context(|| format!("{title} isn't on Commons (any more)"))?;
            let want = s(p, "sha1");
            if s(info, "sha1") != want {
                bail!("{title} was changed on Commons (SHA-1 {} instead of {want}): check it and update {LIST}", s(info, "sha1"));
            }
            let out = dir.join(format!("{want}.jpg"));
            let part = dir.join(format!("{want}.part"));
            println!("↓ {title}");
            // Commons answers 429 to a quick run of downloads, with a Retry-After of 10 minutes that a request
            // inside it starts again (and curl's own --retry gives up on it over HTTP/2): wait it out here.
            // What's already downloaded stays for the next run.
            for attempt in 1.. {
                let mut curl = Command::new("curl");
                curl.args(["-fsSL", "-A", AGENT, "-o"]).arg(&part).arg(s(info, "url"));
                match run(&mut curl) {
                    Ok(()) => break,
                    Err(e) if attempt >= 3 => return Err(e.context(format!("downloading {title}"))),
                    Err(_) => {
                        eprintln!("xtask: Commons is limiting downloads: trying again in 11 minutes, past its Retry-After ({attempt}/2)");
                        std::thread::sleep(std::time::Duration::from_secs(660));
                    }
                }
            }
            let head = std::fs::read(&part)?.into_iter().take(3).collect::<Vec<u8>>();
            if head != [0xFF, 0xD8, 0xFF] || !sha1_ok(&part, want) {
                let _ = std::fs::remove_file(&part);
                bail!("{title}: the download isn't the listed JPEG");
            }
            std::fs::rename(&part, &out)?;
            std::thread::sleep(std::time::Duration::from_secs(6));
        }
    }
    std::fs::copy(root().join(LIST), dir.join("site-photos.json"))?;
    println!("{} photographs in {}", photos.len(), dir.display());
    Ok(())
}

/// The run's site shots as the site's WebPs (1380×880, as the page's <img> sizes say).
fn convert(shots: &Path) -> Result<()> {
    let cwebp = which("cwebp").context("needs cwebp (libwebp: `brew install webp`, `apt install webp`)")?;
    for (shot, img) in SHOTS {
        let png = shots.join(format!("{shot}.png"));
        if !png.is_file() {
            bail!("no {} (did the site steps run?)", png.display());
        }
        let out = root().join(format!("site/img/{img}.webp"));
        run(Command::new(&cwebp).args(["-quiet", "-q", "80", "-m", "6", "-resize", "1380", "880"]).arg(&png).arg("-o").arg(&out))?;
        println!("→ site/img/{img}.webp");
    }
    Ok(())
}

/// og.png (1200×630) from site/og.html, which frames the new day.webp.
fn share_card() -> Result<()> {
    let browser = browser()?;
    let out: PathBuf = std::env::temp_dir().join("siftshot-og.png");
    let _ = std::fs::remove_file(&out);
    let st = Command::new(&browser)
        .args(["--headless=new", "--disable-gpu", "--hide-scrollbars", "--force-device-scale-factor=1", "--window-size=1200,630"])
        .arg("--virtual-time-budget=5000") // the web font
        .arg(format!("--screenshot={}", out.display()))
        .arg(format!("file://{}", root().join("site/og.html").display()))
        .output()?;
    if !st.status.success() || !out.is_file() {
        bail!("{} couldn't render site/og.html: {}", browser.display(), String::from_utf8_lossy(&st.stderr).trim());
    }
    std::fs::copy(&out, root().join("site/og.png"))?;
    println!("→ site/og.png");
    Ok(())
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}

/// Whether `file` has this SHA-1 (shasum on macOS, sha1sum on Linux).
fn sha1_ok(file: &Path, want: &str) -> bool {
    if !file.is_file() {
        return false;
    }
    let out = match which("sha1sum") {
        Some(t) => command_output(Command::new(t).arg(file)),
        None => command_output(Command::new("shasum").args(["-a", "1"]).arg(file)),
    };
    out.is_ok_and(|o| o.split_whitespace().next() == Some(want))
}

fn command_output(cmd: &mut Command) -> Result<String> {
    let o = cmd.output().with_context(|| format!("running {:?}", cmd.get_program()))?;
    if !o.status.success() {
        bail!("{:?} failed: {}", cmd.get_program(), String::from_utf8_lossy(&o.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}
