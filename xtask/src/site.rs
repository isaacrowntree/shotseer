//! `cargo xtask site-shots`: the website's screenshots (site/img/*.webp and og.png) on real photographs.
//!
//! The photographs are listed in e2e/site-photos.json (Wikimedia Commons titles, authors, licences, SHA-1s):
//! they're downloaded into the Linux UI test's fixture folder (`$TMPDIR/shotseer-e2e-linux/site-photos`, kept
//! between runs, never committed), the fixture card is built from them (examples/fixture_card.rs with
//! `SHOTSEER_FIXTURE_PHOTOS`), the UI test's site steps run (e2e/tests/ui/site.rs), and their shots become
//! the site's WebPs (cwebp) and the share card (headless Chrome over site/og.html). Credits: site/licenses.html,
//! generated from the same list (xtask/src/oss.rs). The same list's `clips` are a few seconds of public-domain
//! films (see [`download_clips`]), the card's 3 clips in place of the synthetic ones.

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
    let w = std::env::temp_dir().join("shotseer-e2e-linux");
    if !no_run {
        let dir = w.join("site-photos");
        download(&dir)?;
        e2e_linux(
            None,
            &[
                ("SHOTSEER_FIXTURE_PHOTOS", "/e2e/site-photos".into()),
                ("SHOTSEER_E2E_SITE", "1".into()),
                ("SHOTSEER_E2E_STEPS", STEPS.into()),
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
        let answer = commons_info(&titles)?;
        for p in missing {
            let title = format!("File:{}", s(p, "file"));
            let info = info_of(&answer, &title)?;
            let want = s(p, "sha1");
            if s(info, "sha1") != want {
                bail!("{title} was changed on Commons (SHA-1 {} instead of {want}): check it and update {LIST}", s(info, "sha1"));
            }
            let out = dir.join(format!("{want}.jpg"));
            let part = dir.join(format!("{want}.part"));
            println!("↓ {title}");
            fetch(s(info, "url"), None, &part).with_context(|| format!("downloading {title}"))?;
            let head = std::fs::read(&part)?.into_iter().take(3).collect::<Vec<u8>>();
            if head != [0xFF, 0xD8, 0xFF] || !sha1_ok(&part, want) {
                let _ = std::fs::remove_file(&part);
                bail!("{title}: the download isn't the listed JPEG");
            }
            std::fs::rename(&part, &out)?;
            std::thread::sleep(std::time::Duration::from_secs(6));
        }
    }
    let clips = download_clips(dir, &list)?;
    std::fs::copy(root().join(LIST), dir.join("site-photos.json"))?;
    println!("{} photographs and {clips} film excerpts in {}", photos.len(), dir.display());
    Ok(())
}

/// The listed film excerpts in `dir` as `<sha256>.webm`. Each film's whole file is gigabytes, so only the
/// excerpt is fetched, as two byte ranges of the file Commons holds: its header (EBML header, segment info,
/// tracks: up to the first cluster) and the clusters around the moment, from a keyframe on. Together they
/// make a WebM that ffmpeg reads (timestamps start at the moment, `excerpt.from` seconds before the clip).
/// Checked twice: Commons' SHA-1 of the file (the version the ranges were measured on, so the same bytes)
/// and the SHA-256 of the two ranges as fetched, which is the excerpt's own: no need to hash the whole film.
fn download_clips(dir: &Path, list: &Value) -> Result<usize> {
    let Some(clips) = list["clips"].as_array() else { return Ok(0) };
    let missing: Vec<&Value> = clips
        .iter()
        .filter(|c| !sha256_ok(&dir.join(format!("{}.webm", s(&c["excerpt"], "sha256"))), s(&c["excerpt"], "sha256")))
        .collect();
    if missing.is_empty() {
        return Ok(clips.len());
    }
    let titles: Vec<String> = missing.iter().map(|c| format!("File:{}", s(c, "file"))).collect();
    let answer = commons_info(&titles)?;
    for c in missing {
        let title = format!("File:{}", s(c, "file"));
        let info = info_of(&answer, &title)?;
        let want = s(c, "sha1");
        if s(info, "sha1") != want {
            bail!(
                "{title} was changed on Commons (SHA-1 {} instead of {want}): measure its excerpt again and update {LIST}",
                s(info, "sha1")
            );
        }
        let ex = &c["excerpt"];
        let range = |k: &str| -> Result<(u64, u64)> {
            let r = ex[k].as_array().filter(|r| r.len() == 2).with_context(|| format!("{title}: excerpt.{k} isn't [start, end]"))?;
            Ok((r[0].as_u64().unwrap_or_default(), r[1].as_u64().unwrap_or_default()))
        };
        let sha = s(ex, "sha256");
        let (out, head, body) = (dir.join(format!("{sha}.webm")), dir.join(format!("{sha}.head")), dir.join(format!("{sha}.body")));
        println!("↓ {title} (an excerpt)");
        fetch(s(info, "url"), Some(range("header")?), &head).with_context(|| format!("downloading {title}'s header"))?;
        std::thread::sleep(std::time::Duration::from_secs(6));
        fetch(s(info, "url"), Some(range("range")?), &body).with_context(|| format!("downloading {title}'s excerpt"))?;
        let mut bytes = std::fs::read(&head)?;
        bytes.extend(std::fs::read(&body)?);
        let _ = (std::fs::remove_file(&head), std::fs::remove_file(&body));
        let part = dir.join(format!("{sha}.part"));
        std::fs::write(&part, &bytes)?;
        if !bytes.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) || !sha256_ok(&part, sha) {
            let _ = std::fs::remove_file(&part);
            bail!("{title}: the excerpt isn't the listed one (SHA-256 differs)");
        }
        std::fs::rename(&part, &out)?;
        std::thread::sleep(std::time::Duration::from_secs(6));
    }
    Ok(clips.len())
}

/// Commons' answer for these files (address and SHA-1), in one API request: Commons rate-limits.
fn commons_info(titles: &[String]) -> Result<Value> {
    let answer = command_output(
        Command::new("curl")
            .args(["-fsS", "--get", "-A", AGENT, "https://commons.wikimedia.org/w/api.php"])
            .args(["--data-urlencode", "action=query", "--data-urlencode", "format=json", "--data-urlencode", "formatversion=2"])
            .args(["--data-urlencode", "prop=imageinfo", "--data-urlencode", "iiprop=url|sha1"])
            .arg("--data-urlencode")
            .arg(format!("titles={}", titles.join("|"))),
    )?;
    serde_json::from_str(&answer).context("Commons' answer isn't JSON")
}

/// One file's `imageinfo` in [`commons_info`]'s answer.
fn info_of<'a>(answer: &'a Value, title: &str) -> Result<&'a Value> {
    let pages = answer["query"]["pages"].as_array().context("no pages in Commons' answer")?;
    let norm = answer["query"]["normalized"]
        .as_array()
        .and_then(|n| n.iter().find(|n| n["from"] == title))
        .map_or(title.to_string(), |n| s(n, "to").to_string());
    pages
        .iter()
        .find(|pg| pg["title"] == norm.as_str())
        .and_then(|pg| pg["imageinfo"].get(0))
        .with_context(|| format!("{title} isn't on Commons (any more)"))
}

/// `url` (or the bytes `[start, end)` of it) into `out`. Commons answers 429 to a quick run of downloads, with
/// a Retry-After of 10 minutes that a request inside it starts again (and curl's own --retry gives up on it
/// over HTTP/2): wait it out here. What's already downloaded stays for the next run.
fn fetch(url: &str, range: Option<(u64, u64)>, out: &Path) -> Result<()> {
    for attempt in 1.. {
        let mut curl = Command::new("curl");
        curl.args(["-fsSL", "-A", AGENT, "-o"]).arg(out);
        if let Some((a, b)) = range {
            curl.arg("-r").arg(format!("{a}-{}", b - 1));
        }
        match run(curl.arg(url)) {
            Ok(()) => break,
            Err(e) if attempt >= 3 => return Err(e),
            Err(_) => {
                eprintln!("xtask: Commons is limiting downloads: trying again in 11 minutes, past its Retry-After ({attempt}/2)");
                std::thread::sleep(std::time::Duration::from_secs(660));
            }
        }
    }
    if let Some((a, b)) = range {
        let got = std::fs::metadata(out)?.len();
        if got != b - a {
            bail!("asked for {} bytes of {url}, got {got}", b - a);
        }
    }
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
    let out: PathBuf = std::env::temp_dir().join("shotseer-og.png");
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
    hash_ok(file, "1", want)
}

/// Whether `file` has this SHA-256.
fn sha256_ok(file: &Path, want: &str) -> bool {
    hash_ok(file, "256", want)
}

fn hash_ok(file: &Path, bits: &str, want: &str) -> bool {
    if !file.is_file() || want.is_empty() {
        return false;
    }
    let out = match which(&format!("sha{bits}sum")) {
        Some(t) => command_output(Command::new(t).arg(file)),
        None => command_output(Command::new("shasum").args(["-a", bits]).arg(file)),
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
