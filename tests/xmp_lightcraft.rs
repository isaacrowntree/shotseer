//! The LightCraft handoff (ADR 0019), both directions, through LightCraft's own XMP code at a pinned
//! revision (`tests/lightcraft/mod.rs`): a change on either side that would lose the other's work fails
//! `cargo xtask check`.

#[path = "lightcraft/mod.rs"]
mod lightcraft;

use lightcraft::{Flag, Photo};
use siftshot::develop::Edit;
use siftshot::library::Iptc;
use siftshot::xmp::{Force, Want, carried, lightroom_marks, merge};

const NOW: &str = "2026-11-29T10:00:00+11:00";
const LIGHTROOM: &str = include_str!("fixtures/xmp/lightroom-arw.xmp");

/// What Siftshot writes for a picked, rated, labelled, keyworded, edited photo.
fn siftshot_want() -> Want {
    Want {
        flag: Some("pick".into()),
        rating: Some(4),
        label: Some("Green".into()),
        keywords: Some(vec!["Places|Sydney|Bondi".into(), "surf".into()]),
        iptc: Iptc { title: Some("Morning set".into()), creator: Some("Isaac".into()), city: Some("Sydney".into()), ..Default::default() },
        edit: Edit {
            exposure: 0.7,
            contrast: 15.0,
            highlights: -40.0,
            shadows: 25.0,
            vibrance: 10.0,
            saturation: -5.0,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// LightCraft's settings as it writes them: JSON, with characters XML must escape.
const SETTINGS: &str = r#"{"light":{"exposure":0.35,"contrast":12},"masks":[{"name":"sky & sea <top>","kind":"linear"}],"version":7}"#;

fn lightcraft_photo() -> Photo {
    Photo {
        rating: 2,
        flag: Flag::Reject,
        label: Some("Blue".into()),
        title: "From LightCraft".into(),
        caption: "Graded in LightCraft".into(),
        creator: "Ann".into(),
        copyright: "© Ann".into(),
        city: "Hobart".into(),
        keywords: vec!["Trips|Tasmania".into(), "boats".into()],
        settings: SETTINGS.into(),
    }
}

#[test]
fn a_siftshot_sidecar_reads_correctly_in_lightcraft() {
    let xml = merge(None, "ARW", &siftshot_want(), Force::default(), NOW).unwrap().xml.unwrap();
    let r = lightcraft::read(&xml).unwrap();
    assert_eq!(r.flag, Some(Flag::Pick), "LightCraft reads the flag from lc:flag: {xml}");
    assert_eq!((r.rating, r.label.as_deref()), (Some(4), Some("Green")));
    assert_eq!(r.keywords.as_deref(), Some(&["Places|Sydney|Bondi".to_string(), "surf".to_string()][..]), "{xml}");
    assert_eq!((r.title.as_deref(), r.creator.as_deref(), r.city.as_deref()), (Some("Morning set"), Some("Isaac"), Some("Sydney")));
    assert_eq!(r.settings, None, "Siftshot never writes lc:settings");
    let crs = |k: &str| r.crs.get(k).map(String::as_str);
    assert_eq!(
        [
            crs("light.exposure"),
            crs("light.contrast"),
            crs("light.highlights"),
            crs("light.shadows"),
            crs("color.vibrance"),
            crs("color.saturation")
        ],
        [Some("0.7"), Some("15"), Some("-40"), Some("25"), Some("10"), Some("-5")],
        "LightCraft maps Siftshot's crs: basics: {:?}",
        r.crs
    );
    // A reject and a cleared flag read the same way.
    let mut w = siftshot_want();
    w.flag = Some("reject".into());
    let rejected = merge(Some(&xml), "ARW", &w, Force { flag: true, ..Default::default() }, NOW).unwrap().xml.unwrap();
    assert_eq!(lightcraft::read(&rejected).unwrap().flag, Some(Flag::Reject));
    w.flag = None;
    let cleared = merge(Some(&rejected), "ARW", &w, Force { flag: true, ..Default::default() }, NOW).unwrap().xml.unwrap();
    assert_eq!(lightcraft::read(&cleared).unwrap().flag, Some(Flag::None), "{cleared}");
    assert!(cleared.contains("xmpDM:pick=\"0\""), "Lightroom sees it cleared too: {cleared}");
}

/// The bytes of the `lc:settings` property as written (element form, whatever its prefix).
fn settings_bytes(xml: &str) -> &str {
    let start = xml.find(":settings>").and_then(|i| xml[..i].rfind('<')).unwrap();
    let end = xml[start..]
        .find(":settings>")
        .and_then(|i| xml[start + i + 1..].find(":settings>").map(|j| start + i + 1 + j + ":settings>".len()))
        .unwrap();
    &xml[start..end]
}

#[test]
fn a_lightcraft_sidecar_keeps_lightcrafts_work_when_siftshot_changes_a_mark() {
    // LightCraft saves over Lightroom's sidecar (as it would after reading it), then Siftshot rewrites it.
    let lc = lightcraft::save(Some(LIGHTROOM), &lightcraft_photo()).unwrap();
    let before = lightcraft::read(&lc).unwrap();
    assert_eq!((before.flag, before.settings.as_deref()), (Some(Flag::Reject), Some(SETTINGS)), "{lc}");
    let settings = settings_bytes(&lc).to_string();

    // Siftshot only knows LightCraft's marks once read back; the user then picks it and adds a star.
    let c = carried(&lc);
    assert_eq!(
        (c.flag.as_deref(), c.rating, c.label.as_deref()),
        (Some("reject"), Some(2), Some("Blue")),
        "Siftshot reads LightCraft's flag"
    );
    let want = Want {
        flag: Some("pick".into()),
        rating: Some(3),
        label: c.label.clone(),
        keywords: Some(c.keywords.clone()),
        iptc: c.iptc.clone(),
        ..Default::default()
    };
    let out = merge(Some(&lc), "ARW", &want, Force { flag: true, rating: true, ..Default::default() }, NOW).unwrap();
    let xml = out.xml.unwrap();

    assert!(xml.contains(&settings), "lc:settings byte for byte:\n{settings}\n---\n{xml}");
    let after = lightcraft::read(&xml).unwrap();
    assert_eq!(after.flag, Some(Flag::Pick), "the new flag reaches LightCraft");
    assert_eq!(after.rating, Some(3));
    assert_eq!(after.settings.as_deref(), Some(SETTINGS));
    // Every other LightCraft field reads as it did.
    assert_eq!(
        (after.label, after.title, after.caption, after.creator, after.copyright, after.city, after.keywords),
        (before.label, before.title, before.caption, before.creator, before.copyright, before.city, before.keywords)
    );
    // Every property LightCraft (or Lightroom before it) wrote is still there with its value, except the marks changed.
    for (k, v) in &before.properties {
        if ["xmp:Rating", "lc:flag", "xmp:MetadataDate"].contains(&k.as_str()) || k.starts_with("xmpDM:") {
            continue;
        }
        assert_eq!(after.properties.get(k), Some(v), "{k} kept");
    }
    // Lightroom's develop settings and history survive both editors.
    assert!(xml.contains("crs:Table_5C4F7EC75801614F12C239234B9FE62C") && xml.contains("<xmpMM:History>"), "{xml}");

    // LightCraft saves again over Siftshot's: Siftshot's flag and bookkeeping survive LightCraft's merge.
    let mut p = lightcraft_photo();
    p.flag = Flag::Pick;
    p.rating = 3;
    let again = lightcraft::save(Some(&xml), &p).unwrap();
    assert_eq!(carried(&again).flag.as_deref(), Some("pick"));
    assert!(again.contains("xmpDM:pick=\"1\""), "LightCraft keeps Lightroom's pick byte for byte: {again}");
}

#[test]
fn lc_is_found_by_namespace_uri_not_prefix() {
    // LightCraft's namespace under another prefix, and a stranger's namespace under `lc`.
    let xml = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/"
    xmlns:lc="http://example.com/not-lightcraft/"
    xmlns:light="http://ns.lightcraft.app/lc/1.0/"
   photoshop:SidecarForExtension="ARW"
   lc:flag="pick"
   light:flag="reject">
   <light:settings>{"a":1}</light:settings>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>
"#;
    assert_eq!(carried(xml).flag.as_deref(), Some("reject"), "light:flag is LightCraft's; lc:flag here is someone else's");
    assert_eq!(lightcraft::read(xml).unwrap().flag, Some(Flag::Reject), "LightCraft agrees");
    let want = Want { flag: Some("pick".into()), ..Default::default() };
    let out = merge(Some(xml), "ARW", &want, Force { flag: true, ..Default::default() }, NOW).unwrap().xml.unwrap();
    assert!(
        out.contains("light:flag=\"pick\"")
            && out.contains("lc:flag=\"pick\"")
            && out.contains("xmlns:lc=\"http://example.com/not-lightcraft/\""),
        "{out}"
    );
    assert!(!out.contains("lc2:"), "no second binding of LightCraft's namespace: {out}");
    assert!(out.contains(r#"<light:settings>{"a":1}</light:settings>"#), "{out}");
    assert_eq!(lightcraft::read(&out).unwrap().flag, Some(Flag::Pick));
    // The stranger's lc:flag is never touched (it said pick before, by coincidence; make it say something else).
    let odd = xml.replace("lc:flag=\"pick\"", "lc:flag=\"maybe\"");
    let out = merge(Some(&odd), "ARW", &want, Force { flag: true, ..Default::default() }, NOW).unwrap().xml.unwrap();
    assert!(out.contains("lc:flag=\"maybe\""), "{out}");
}

/// Newest wins between `xmpDM:pick` and `lc:flag` (ADR 0019 addendum), on read and on write.
#[test]
fn lc_flag_and_pick_newest_wins() {
    let ours = merge(None, "ARW", &Want { flag: Some("pick".into()), ..Default::default() }, Force::default(), NOW).unwrap().xml.unwrap();
    assert!(ours.contains("xmpDM:pick=\"1\"") && ours.contains("lc:flag=\"pick\""), "{ours}");
    assert_eq!(lightroom_marks(&ours).flag, None, "both halves are Siftshot's own");

    // LightCraft rejects it after Siftshot's write: the changed half is newer, on read…
    let lc_changed = lightcraft::save(Some(&ours), &Photo { flag: Flag::Reject, ..Default::default() }).unwrap();
    assert_eq!(carried(&lc_changed).flag.as_deref(), Some("reject"));
    assert_eq!(lightroom_marks(&lc_changed).flag.as_deref(), Some("reject"));
    // …and on an unforced write Siftshot leaves both halves (no older flag pushed into one), reporting it.
    let m = merge(Some(&lc_changed), "ARW", &Want { flag: Some("pick".into()), ..Default::default() }, Force::default(), NOW).unwrap();
    assert!(m.changes.iter().all(|c| !c.starts_with("flag")), "{:?}", m.changes);
    assert!(m.kept.iter().any(|k| k == "flag: LightCraft's (reject)"), "{:?}", m.kept);
    // The user flags in Siftshot afterwards: newer still, both halves follow.
    let m = merge(
        Some(&lc_changed),
        "ARW",
        &Want { flag: Some("pick".into()), ..Default::default() },
        Force { flag: true, ..Default::default() },
        NOW,
    )
    .unwrap();
    let x = m.xml.unwrap();
    assert!(x.contains("xmpDM:pick=\"1\"") && lightcraft::read(&x).unwrap().flag == Some(Flag::Pick), "{x}");
    assert_eq!(m.changes.iter().filter(|c| c.starts_with("flag")).count(), 1, "one change for people: {:?}", m.changes);

    // LightCraft clears the flag (lc:flag="none") while xmpDM:pick is still Siftshot's: cleared wins.
    let cleared = lightcraft::save(Some(&ours), &Photo::default()).unwrap();
    assert_eq!(carried(&cleared).flag, None, "{cleared}");

    // Lightroom changes its half: Lightroom wins.
    let lr = ours.replace("xmpDM:pick=\"1\"", "xmpDM:pick=\"-1\"");
    assert_eq!(carried(&lr).flag.as_deref(), Some("reject"));
    let m = merge(Some(&lr), "ARW", &Want { flag: Some("pick".into()), ..Default::default() }, Force::default(), NOW).unwrap();
    assert!(m.kept.iter().any(|k| k == "flag: Lightroom's (reject)"), "{:?}", m.kept);

    // No Siftshot marker at all: a flag beats LightCraft's routine "none"…
    let both = |pick: &str, flag: &str| {
        LIGHTROOM.replace("xmpDM:pick=\"0\"", &format!("xmpDM:pick=\"{pick}\"")).replace(
            "crs:RawFileName=\"DSC00611.ARW\">",
            &format!("crs:RawFileName=\"DSC00611.ARW\"\n   xmlns:lc=\"{}\" lc:flag=\"{flag}\">", lightcraft::LC_NS),
        )
    };
    assert_eq!(carried(&both("1", "none")).flag.as_deref(), Some("pick"));
    assert_eq!(carried(&both("0", "reject")).flag.as_deref(), Some("reject"));
    // …and a pick against a reject, with nothing to tell which is newer: Lightroom's xmpDM:pick.
    assert_eq!(carried(&both("-1", "pick")).flag.as_deref(), Some("reject"));
    assert_eq!(lightroom_marks(&both("1", "reject")).flag.as_deref(), Some("pick"));
}

#[test]
fn the_pinned_revision_is_written_down() {
    assert_eq!(lightcraft::LIGHTCRAFT_REV.len(), 40);
    let manifest = include_str!("../Cargo.toml");
    assert!(manifest.contains("rev = \"b2d2a1e948c43d95aa769d4f0a06fe6b869edc39\""), "craft-libs is pinned at LightCraft's revision");
}

/// The CLI side of the handoff: `siftshot edit` (Lightroom's settings read back, nothing written),
/// `siftshot editors` and `siftshot open-in`, all with --json. Editors come from `SIFTSHOT_TEST_EDITORS`
/// (set on the child only), so nothing real is looked for or started.
#[cfg(unix)]
#[test]
fn the_cli_reads_lightroom_back_and_opens_photos_in_lightcraft() {
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;
    let t = tempfile::tempdir().unwrap();
    let day = t.path().join("Photos/2026/2026-11-29");
    std::fs::create_dir_all(t.path().join("Photos/.siftshot")).unwrap();
    std::fs::create_dir_all(&day).unwrap();
    let raw = day.join("DSC00611.ARW");
    std::fs::write(&raw, b"not really a raw").unwrap();
    let sidecar = LIGHTROOM.replace("crs:Exposure2012=\"0.00\"", "crs:Exposure2012=\"+0.65\"");
    std::fs::write(day.join("DSC00611.xmp"), &sidecar).unwrap();
    let cli = |args: &[&str]| {
        let o = Command::new(env!("CARGO_BIN_EXE_siftshot"))
            .args(args)
            .env("SIFTSHOT_CONFIG", t.path().join("settings.json"))
            .env("SIFTSHOT_TEST_EDITORS", t.path().join("editors"))
            .output()
            .unwrap();
        assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
        serde_json::from_slice::<serde_json::Value>(&o.stdout).unwrap()
    };
    let r = raw.to_str().unwrap();
    let e = cli(&["edit", r, "--json"]);
    assert_eq!(e["photos"][0]["source"], "lightroom", "{e}");
    assert_eq!(e["photos"][0]["edit"]["exposure"].as_f64().map(|v| (v * 100.0).round()), Some(65.0));
    assert_eq!(std::fs::read_to_string(day.join("DSC00611.xmp")).unwrap(), sidecar, "nothing written");

    assert_eq!(cli(&["editors", "--json"])["editors"], serde_json::json!([]), "nothing installed");
    let dir = t.path().join("editors");
    std::fs::create_dir_all(&dir).unwrap();
    let got = t.path().join("opened.txt");
    let script = dir.join("lightcraft");
    std::fs::write(&script, format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}.part' && mv '{0}.part' '{0}'\n", got.display())).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let ed = cli(&["editors", "--json"]);
    assert_eq!((ed["editors"][0]["editor"].as_str(), ed["editors"][0]["name"].as_str()), (Some("lightcraft"), Some("LightCraft")), "{ed}");
    let o = cli(&["open-in", "lightcraft", r, "--json"]);
    assert_eq!(o["editor"], "lightcraft");
    // An editor that isn't installed can't run here: exit 3 with its code, nothing started.
    let no = Command::new(env!("CARGO_BIN_EXE_siftshot"))
        .args(["open-in", "lightroom", r, "--json"])
        .env("SIFTSHOT_CONFIG", t.path().join("settings.json"))
        .env("SIFTSHOT_TEST_EDITORS", t.path().join("editors"))
        .output()
        .unwrap();
    let err: serde_json::Value = serde_json::from_slice(&no.stderr).unwrap();
    assert_eq!((no.status.code(), err["error"]["code"].as_str()), (Some(3), Some("not_installed")), "{err}");
    // The editor runs alongside, never waited for: wait for it here.
    let start = std::time::Instant::now();
    while !got.exists() && start.elapsed() < std::time::Duration::from_secs(20) {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(std::fs::read_to_string(&got).unwrap().trim(), r, "LightCraft was given the RAW");
}
