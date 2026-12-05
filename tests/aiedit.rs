//! Editing as an agent (stream AIEDIT), run as an agent would: the real `shotseer` binary, no
//! terminal, its own settings, home and a synthetic library in a scratch folder. The loop: look →
//! subjects → suggest-edit → render --suggested → suggestions → apply-suggestion / dismiss.

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

struct Scratch {
    t: tempfile::TempDir,
}

impl Scratch {
    fn new() -> Scratch {
        let s = Scratch { t: tempfile::tempdir().unwrap() };
        fs::create_dir_all(s.path("home")).unwrap();
        s
    }
    fn path(&self, p: &str) -> PathBuf {
        self.t.path().join(p)
    }
    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_shotseer"))
            .env("SHOTSEER_CONFIG", self.path("settings.json"))
            .env("SHOTSEER_CATALOGS", self.path("catalogs"))
            .env("SHOTSEER_TEST_INSTANCE", "1")
            .env("SHOTSEER_FACES", "off")
            .env("HOME", self.path("home"))
            .env("SHOTSEER_LOG", "warn")
            .stdin(Stdio::null())
            .args(args)
            .output()
            .unwrap()
    }
    /// A library with one day of two dim synthetic frames.
    fn library(&self) -> (PathBuf, PathBuf, PathBuf) {
        let lib = self.path("Photos");
        let day = lib.join("2026/2026-11-30");
        fs::create_dir_all(lib.join(".shotseer")).unwrap();
        fs::create_dir_all(&day).unwrap();
        let mut files = vec![];
        for (i, name) in ["DSC01049.JPG", "DSC01050.JPG"].iter().enumerate() {
            let img = image::RgbImage::from_fn(900, 600, |x, y| {
                let d = (x as f32 - 500.0).hypot(y as f32 - 280.0);
                if d < 60.0 {
                    image::Rgb([70, 48, 38])
                } else if x < 200 {
                    image::Rgb([90, 25, 120])
                } else {
                    image::Rgb([18 + i as u8, 18, 24])
                }
            });
            let f = day.join(name);
            fs::write(&f, shotseer::preview::encode_jpeg(&img, 90).unwrap()).unwrap();
            files.push(f);
        }
        (day, files[0].clone(), files[1].clone())
    }
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn json(o: &Output) -> Value {
    serde_json::from_slice(&o.stdout).unwrap_or_else(|e| {
        panic!("stdout isn't JSON ({e}):\n{}\nstderr:\n{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
    })
}

fn error(o: &Output) -> Value {
    let err = String::from_utf8_lossy(&o.stderr);
    let line = err.lines().rev().find(|l| l.starts_with('{')).unwrap_or_else(|| panic!("no JSON error:\n{err}"));
    serde_json::from_str::<Value>(line).unwrap()["error"].clone()
}

fn mean(p: &Path) -> f64 {
    let i = image::open(p).unwrap().to_rgb8();
    i.pixels().map(|p| p[1] as f64).sum::<f64>() / (i.width() * i.height()) as f64
}

/// `look` writes cropped previews of the current edit to a temp folder with stats; marked subjects
/// are reported as the owner's, in the cropped frame, and win over faces.
#[test]
fn look_shows_frames_cropped_with_marked_subjects() {
    let sc = Scratch::new();
    let (day, a, _) = sc.library();
    shotseer::develop::save_edit(&a, &shotseer::develop::Edit { crop: Some([0.25, 0.0, 0.5, 1.0]), ..Default::default() }).unwrap();
    let out = sc.path("look");
    let o = sc.run(&["look", s(&day), "--size", "400", "--out", s(&out), "--json"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let v = json(&o);
    assert_eq!(v["command"], "look");
    let frames = v["frames"].as_array().unwrap();
    assert_eq!(frames.len(), 2);
    let f = &frames[0];
    assert!(Path::new(f["preview"].as_str().unwrap()).is_file());
    assert_eq!((f["width"].as_u64(), f["height"].as_u64()), (Some(300), Some(400)), "cropped: half the width");
    assert_eq!(f["geometry"]["crop"][0].as_f64(), Some(0.25));
    assert!(f["stats"]["median"].as_f64().unwrap() < 0.2, "a dim frame");
    assert_eq!(f["subjects_marked"], false);
    // Two subjects marked: refused without --yes, nothing with --dry-run, kept with --yes.
    let set = r#"[{"x":0.5,"y":0.45,"r":0.1},{"x":0.3,"y":0.6,"r":0.08}]"#;
    let o = sc.run(&["subjects", s(&a), "--set", set, "--json"]);
    assert_eq!((o.status.code(), error(&o)["code"].as_str()), (Some(4), Some("needs_confirmation")));
    let o = sc.run(&["subjects", s(&a), "--set", set, "--dry-run", "--json"]);
    assert_eq!(json(&o)["dry_run"], true);
    assert!(json(&sc.run(&["subjects", s(&a), "--json"]))["subjects"].as_array().unwrap().is_empty());
    let o = sc.run(&["subjects", s(&a), "--set", set, "--yes", "--json"]);
    assert_eq!(json(&o)["subjects"].as_array().unwrap().len(), 2);
    let v = json(&sc.run(&["look", s(&a), "--size", "400", "--out", s(&out), "--json"]));
    let f = &v["frames"][0];
    assert_eq!(f["subjects_marked"], true);
    assert!((f["subjects"][0]["x"].as_f64().unwrap() - 0.5).abs() < 1e-4, "{f}");
    assert!(f["stats"]["subject"].as_f64().is_some());
    // --picks: none picked yet.
    let o = sc.run(&["look", s(&day), "--picks", "--json"]);
    assert_eq!(error(&o)["code"], "not_found");
}

/// The loop: suggest (agent params and --auto), check with render --suggested, list, apply as one
/// change keeping the crop; a crop changed since makes a suggestion stale and apply skips it.
#[test]
fn suggest_render_apply_keeps_the_crop_and_stale_is_skipped() {
    let sc = Scratch::new();
    let (day, a, b) = sc.library();
    let crop = shotseer::develop::Edit { crop: Some([0.1, 0.05, 0.8, 0.9]), angle: 1.5, ..Default::default() };
    shotseer::develop::save_edit(&a, &crop).unwrap();
    // The agent's half can't touch the crop.
    let o = sc.run(&["suggest-edit", s(&a), "--params", r#"{"crop":[0,0,0.5,0.5]}"#, "--reason", "x", "--yes", "--json"]);
    assert_eq!((o.status.code(), error(&o)["code"].as_str()), (Some(2), Some("usage")));
    let o = sc.run(&["suggest-edit", s(&a), "--params", r#"{"exposure":1}"#, "--yes", "--json"]);
    assert_eq!(error(&o)["code"], "usage", "a reason is needed");
    // Dry run stores nothing.
    let params = r#"{"exposure":1.6,"blacks":-40,"rolloff":50,"purple_sat":-30,"skin_lum":10,"mask":{"ellipses":[{"cx":0.55,"cy":0.47,"rx":0.26,"ry":0.32}],"ev":1.3},"pop":35,"sheen":40,"mist":40}"#;
    let o = sc.run(&["suggest-edit", s(&a), "--params", params, "--reason", "faces +1.6 EV, purple tamed", "--dry-run", "--json"]);
    assert!((json(&o)["look"]["exposure"].as_f64().unwrap() - 1.6).abs() < 1e-5);
    assert_eq!(
        (json(&o)["look"]["pop"].as_f64(), json(&o)["look"]["sheen"].as_f64(), json(&o)["look"]["mist"].as_f64()),
        (Some(35.0), Some(40.0), Some(40.0)),
        "--params takes pop, sheen and mist"
    );
    let o = sc.run(&["suggest-edit", s(&a), "--params", r#"{"pop":500}"#, "--reason", "x", "--dry-run", "--json"]);
    assert_eq!(json(&o)["look"]["pop"].as_f64(), Some(100.0), "held in range");
    assert!(json(&sc.run(&["suggestions", s(&day), "--json"]))["suggestions"].as_array().unwrap().is_empty());
    let o = sc.run(&["suggest-edit", s(&a), "--params", params, "--reason", "faces +1.6 EV, purple tamed", "--yes", "--json"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(json(&o)["by"], "agent");
    // --auto on the other frame: brighter, a mask.
    let o = sc.run(&["suggest-edit", s(&b), "--auto", "--yes", "--json"]);
    let v = json(&o);
    assert_eq!(v["by"], "auto");
    assert!(v["look"]["exposure"].as_f64().unwrap() > 0.5 && v["look"]["mask"].is_object(), "{v}");
    // render --suggested is brighter than the edit now.
    let (now, sug) = (sc.path("now.jpg"), sc.path("sug.jpg"));
    assert!(sc.run(&["render", s(&a), "--out", s(&now), "--size", "500", "--json"]).status.success());
    let r = json(&sc.run(&["render", s(&a), "--suggested", "--out", s(&sug), "--size", "500", "--json"]));
    assert_eq!(r["suggested"], true);
    assert!(mean(&sug) > mean(&now) + 5.0, "{} vs {}", mean(&sug), mean(&now));
    let list = json(&sc.run(&["suggestions", s(&day), "--json"]));
    assert_eq!(list["suggestions"].as_array().unwrap().len(), 2);
    assert_eq!(list["suggestions"][0]["stale"], false);
    // The owner crops b again: its suggestion is stale.
    shotseer::develop::save_edit(&b, &shotseer::develop::Edit { crop: Some([0.0, 0.0, 0.6, 0.6]), ..Default::default() }).unwrap();
    let list = json(&sc.run(&["suggestions", s(&day), "--json"]));
    assert_eq!(list["suggestions"][1]["stale"], true);
    // Apply the day: dry run changes nothing; then a applied, b skipped as stale.
    let o = json(&sc.run(&["apply-suggestion", "--day", s(&day), "--dry-run", "--json"]));
    assert_eq!((o["done"].as_array().unwrap().len(), o["skipped"].as_array().unwrap().len()), (1, 1));
    assert_eq!(shotseer::develop::edit_for(&a).exposure, 0.0);
    let o = sc.run(&["apply-suggestion", "--day", s(&day), "--json"]);
    assert_eq!(o.status.code(), Some(4), "asks first");
    let o = json(&sc.run(&["apply-suggestion", "--day", s(&day), "--yes", "--json"]));
    assert!(o["skipped"][0]["why"].as_str().unwrap().contains("stale"), "{o}");
    let e = shotseer::develop::edit_for(&a);
    assert_eq!((e.exposure, e.blacks, e.angle, e.pop, e.sheen, e.mist), (1.6, -40.0, 1.5, 35.0, 40.0, 40.0));
    assert_eq!(e.process, shotseer::develop::PROCESS, "a suggestion renders with the current process (Mist and later)");
    assert_eq!(e.crop, crop.crop, "the owner's crop kept");
    assert!(shotseer::develop::suggest::get(&a).is_none());
    // Dismiss the stale one.
    let o = json(&sc.run(&["dismiss-suggestion", s(&b), "--json"]));
    assert_eq!(o["done"].as_array().unwrap().len(), 1);
    assert!(json(&sc.run(&["suggestions", s(&day), "--json"]))["suggestions"].as_array().unwrap().is_empty());
}

/// With subjects marked, `--auto` centres the vignette on their union, not the frame.
#[test]
fn auto_centres_the_mask_on_marked_subjects() {
    let sc = Scratch::new();
    let (_, a, _) = sc.library();
    assert!(
        sc.run(&["subjects", s(&a), "--set", r#"[{"x":0.7,"y":0.3,"r":0.05},{"x":0.8,"y":0.4,"r":0.05}]"#, "--yes", "--json"])
            .status
            .success()
    );
    let v = json(&sc.run(&["suggest-edit", s(&a), "--auto", "--dry-run", "--json"]));
    let e = &v["look"]["mask"]["ellipses"][0];
    assert!((e["cx"].as_f64().unwrap() - 0.75).abs() < 1e-3 && (e["cy"].as_f64().unwrap() - 0.35).abs() < 1e-3, "{v}");
    assert!(v["reason"].as_str().unwrap().contains("marked subjects"), "{v}");
}
