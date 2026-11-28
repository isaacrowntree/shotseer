//! The tool runner and conformance check against Siftshot's fake tool (`siftshot tools fake`, which
//! follows the contract and can be told to misbehave via SIFTSHOT_FAKE_TOOL), plus the real
//! clean-backdrop and focalcut when installed (ignored: they need installing, clean-backdrop its 973 MB
//! model). The fake tool's clip modes (`timeline`: clips → one file; `split`: a clip → two) stand in for
//! focalcut's timelines and subject clips.

use siftshot::tools::contract::{Event, Exit};
use siftshot::tools::runner::{self, Cancel, Limits, RunArgs};
use siftshot::tools::{Source, Tool, check, jpeg, outputs};
use std::path::{Path, PathBuf};
use std::time::Duration;

fn fake(flags: &str) -> Tool {
    Tool {
        id: "fake-tool".into(),
        command: vec![PathBuf::from(env!("CARGO_BIN_EXE_siftshot")), "tools".into(), "fake".into()],
        env: vec![("SIFTSHOT_FAKE_TOOL".into(), flags.into())],
        source: Source::Given,
    }
}

fn photos(dir: &Path, n: usize) -> Vec<PathBuf> {
    std::fs::create_dir_all(dir).expect("dir");
    let s = jpeg::sample().expect("sample");
    (0..n)
        .map(|i| {
            let p = dir.join(format!("p{i}.jpg"));
            std::fs::write(&p, &s).expect("write");
            p
        })
        .collect()
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir).expect("dir").flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

fn quick() -> Limits {
    Limits { idle: Duration::from_secs(30), grace: Duration::from_secs(10) }
}

#[test]
fn describe_is_parsed_into_controls_and_valid() {
    let (d, raw) = runner::describe(&fake("")).expect("describe");
    assert_eq!(d.id, "fake-tool");
    assert!(siftshot::tools::schema::validate_describe(&raw).is_empty());
    let keys: Vec<String> = d.controls().into_iter().map(|p| p.key).collect();
    assert_eq!(keys, ["brightness", "invert", "tint", "note"]);
    assert_eq!(d.defaults()["brightness"], 30);
    assert!(d.cant_run_here().is_none());
    let (d, _) = runner::describe(&fake("nohw")).expect("describe");
    assert!(d.cant_run_here().is_some_and(|n| n.contains("imaginary GPU")));
}

#[test]
fn run_streams_events_and_writes_new_files() {
    let t = tempfile::tempdir().expect("tmp");
    let mut inputs = photos(t.path(), 2);
    let junk = t.path().join("notes.txt");
    std::fs::write(&junk, b"x").expect("write");
    inputs.push(junk);
    let mut seen = vec![];
    let a = RunArgs { inputs: inputs.clone(), params: serde_json::Map::new(), preview: false, out: None };
    let rep = runner::run(&fake(""), &a, &mut |e| seen.push(e.clone()), &Cancel::new(), quick()).expect("run");
    assert_eq!(rep.exit(), Exit::SomeFailed);
    assert_eq!(seen, rep.events);
    assert!(matches!(rep.events.first(), Some(Event::Start { total: 3 })));
    assert!(matches!(rep.events.last(), Some(Event::End { ok: 2, failed: 1, cancelled: false })));
    assert_eq!(rep.results().len(), 2);
    assert_eq!(rep.errors().len(), 1);
    assert!(rep.stray.is_empty());
    for (i, o) in rep.results() {
        assert_ne!(i, o);
        let b = std::fs::read(&o).expect("output");
        assert!(jpeg::xmp(&b).is_some_and(|x| x.contains("CreatorTool")));
        assert_eq!(jpeg::icc(&b), Some(jpeg::tiny_icc()));
    }
    assert!(rep.problem().is_some_and(|p| p.contains("1 of the photos failed")));
}

#[test]
fn bad_params_and_no_hardware_have_their_exit_codes() {
    let t = tempfile::tempdir().expect("tmp");
    let inputs = photos(t.path(), 1);
    let mut params = serde_json::Map::new();
    params.insert("brightness".into(), serde_json::json!(500));
    let a = RunArgs { inputs: inputs.clone(), params, preview: false, out: None };
    let rep = runner::run(&fake(""), &a, &mut |_| {}, &Cancel::new(), quick()).expect("run");
    assert_eq!(rep.exit(), Exit::BadArgs);
    assert!(rep.problem().is_some_and(|p| p.contains("brightness")));
    let a = RunArgs { inputs, params: serde_json::Map::new(), preview: false, out: None };
    let rep = runner::run(&fake("nohw"), &a, &mut |_| {}, &Cancel::new(), quick()).expect("run");
    assert_eq!(rep.exit(), Exit::CantRun);
    assert!(rep.problem().is_some_and(|p| p.contains("imaginary GPU")));
}

#[test]
fn cancel_stops_it_and_nothing_partial_is_left() {
    let t = tempfile::tempdir().expect("tmp");
    let inputs = photos(&t.path().join("in"), 5);
    let out = t.path().join("out");
    let cancel = Cancel::new();
    let c2 = cancel.clone();
    let mut results = 0;
    let a = RunArgs { inputs, params: serde_json::Map::new(), preview: false, out: Some(out.clone()) };
    let rep = runner::run(
        &fake("slow=400"),
        &a,
        &mut |e| {
            if matches!(e, Event::Result { .. }) {
                results += 1;
                c2.cancel(); // mid-way through the second photo's partial file
            }
        },
        &cancel,
        quick(),
    )
    .expect("run");
    assert!(rep.cancelled && !rep.killed);
    assert_eq!(rep.exit(), Exit::Cancelled);
    assert!(matches!(rep.events.last(), Some(Event::End { cancelled: true, .. })));
    assert_eq!(names(&out), ["p0_fake.jpg"], "only the finished output");
    assert_eq!(results, 1);
}

#[test]
fn a_silent_tool_times_out_and_is_stopped() {
    let t = tempfile::tempdir().expect("tmp");
    let inputs = photos(t.path(), 1);
    let a = RunArgs { inputs, params: serde_json::Map::new(), preview: false, out: None };
    let limits = Limits { idle: Duration::from_millis(300), grace: Duration::from_secs(5) };
    let rep = runner::run(&fake("slow=5000"), &a, &mut |_| {}, &Cancel::new(), limits).expect("run");
    assert!(rep.timed_out);
    assert_eq!(rep.problem().as_deref(), Some("The tool stopped responding and was stopped."));
    assert_eq!(names(t.path()), ["p0.jpg"], "its partial file was cleaned up by the tool");
}

#[test]
fn outputs_are_recorded_against_their_originals_and_follow_moves() {
    let t = tempfile::tempdir().expect("tmp");
    let lib = t.path();
    std::fs::create_dir_all(lib.join(".siftshot")).expect("state");
    let inputs = photos(&lib.join("2026-11-28"), 1);
    let tool = fake("");
    let (d, _) = runner::describe(&tool).expect("describe");
    let mut params = d.defaults();
    params.insert("brightness".into(), serde_json::json!(55));
    let a = RunArgs { inputs, params, preview: false, out: None };
    let rep = siftshot::tools::run_and_record(&tool, &d, &a, &mut |_| {}, &Cancel::new()).expect("run");
    assert_eq!(rep.exit(), Exit::Ok);
    let links = outputs::load(lib);
    let l = links.get("2026-11-28/p0_fake.jpg").expect("recorded");
    assert_eq!((l.original.as_str(), l.tool.as_str(), l.version.as_str()), ("2026-11-28/p0.jpg", "fake-tool", "0.1.0"));
    assert!(l.params.contains("\"brightness\":55"));
    // The day is renamed: both ends of the link follow.
    let from = siftshot::relpath::RelPath::parse("2026-11-28").expect("rel");
    let to = siftshot::relpath::RelPath::parse("2026-11-28 Studio").expect("rel");
    assert!(siftshot::photo_state::rekey(lib, &siftshot::photo_state::Moves::folder(from, to)).is_empty());
    let l = outputs::load(lib).remove("2026-11-28 Studio/p0_fake.jpg").expect("moved");
    assert_eq!(l.original, "2026-11-28 Studio/p0.jpg");
}

#[test]
fn the_fake_tool_conforms_and_broken_ones_are_caught() {
    let t = tempfile::tempdir().expect("tmp");
    let r = check::check(&fake("slow=150"), &t.path().join("ok"));
    assert!(r.ok, "{:#?}", r.steps);
    for (flags, step) in [
        ("leave-partial,slow=300", "nothing partial left"),
        ("no-metadata", "output keeps EXIF"),
        ("bad-describe", "describe"),
        ("overwrite", "output is a new file"),
        ("nohw", "can run here"),
    ] {
        let r = check::check(&fake(flags), &t.path().join(flags.replace([',', '='], "_")));
        assert!(!r.ok, "{flags} passed");
        assert!(r.steps.iter().any(|s| !s.ok && s.name.starts_with(step)), "{flags}: no failed {step:?} in {:#?}", r.steps);
    }
}

/// Stand-in clips (the fake clip tools read only the extension and the bytes).
fn clips(dir: &Path, n: usize) -> Vec<PathBuf> {
    std::fs::create_dir_all(dir).expect("dir");
    (0..n)
        .map(|i| {
            let p = dir.join(format!("C{i:04}.MP4"));
            std::fs::write(&p, format!("clip {i}").repeat(200)).expect("write");
            p
        })
        .collect()
}

#[test]
fn a_timeline_is_one_result_for_every_clip_and_recorded_against_them_all() {
    let t = tempfile::tempdir().expect("tmp");
    let lib = t.path();
    std::fs::create_dir_all(lib.join(".siftshot")).expect("state");
    let mut inputs = clips(&lib.join("2026-11-28"), 3);
    let junk = lib.join("2026-11-28").join("notes.txt");
    std::fs::write(&junk, b"x").expect("write");
    inputs.push(junk);
    let tool = fake("timeline");
    let (d, raw) = runner::describe(&tool).expect("describe");
    assert!(siftshot::tools::schema::validate_describe(&raw).is_empty());
    assert_eq!((d.inputs.kinds.as_slice(), d.outputs.kind.as_str()), (&["clip".to_string()][..], "file"));
    let a = RunArgs { inputs: inputs.clone(), params: d.defaults(), preview: false, out: None };
    let rep = siftshot::tools::run_and_record(&tool, &d, &a, &mut |_| {}, &Cancel::new()).expect("run");
    assert_eq!(rep.exit(), Exit::SomeFailed, "notes.txt isn't a clip");
    let made = rep.made();
    assert_eq!(made.len(), 1, "one output for all the clips");
    let abs = |p: &Path| std::path::absolute(p).unwrap().display().to_string();
    assert_eq!(made[0].inputs, inputs[..3].iter().map(|p| abs(p)).collect::<Vec<_>>());
    assert_eq!(made[0].kind.as_deref(), Some("file"));
    assert_eq!(rep.covered().len(), 3);
    assert!(matches!(rep.events.last(), Some(Event::End { ok: 3, failed: 1, .. })));
    // Recorded against every clip; each clip lists it as made from it; moves carry all of them.
    let links = outputs::load(lib);
    let l = links.get("2026-11-28/C0000_fake.txt").expect("recorded");
    assert_eq!(l.original, "2026-11-28/C0000.MP4");
    assert_eq!(l.also, ["2026-11-28/C0001.MP4", "2026-11-28/C0002.MP4"]);
    for c in ["C0000", "C0001", "C0002"] {
        let m = outputs::made_from(lib, &format!("2026-11-28/{c}.MP4"));
        assert_eq!(m.iter().map(|l| l.output.as_str()).collect::<Vec<_>>(), ["2026-11-28/C0000_fake.txt"], "{c}");
    }
    let from = siftshot::relpath::RelPath::parse("2026-11-28").expect("rel");
    let to = siftshot::relpath::RelPath::parse("2026-11-28 Wedding").expect("rel");
    assert!(siftshot::photo_state::rekey(lib, &siftshot::photo_state::Moves::folder(from, to)).is_empty());
    let l = outputs::load(lib).remove("2026-11-28 Wedding/C0000_fake.txt").expect("moved");
    assert_eq!(l.original, "2026-11-28 Wedding/C0000.MP4");
    assert_eq!(l.also, ["2026-11-28 Wedding/C0001.MP4", "2026-11-28 Wedding/C0002.MP4"]);
    // A photo output's line keeps the six columns it always had.
    let tsv = std::fs::read_to_string(outputs::path(lib)).expect("tsv");
    assert!(tsv.lines().any(|l| l.split('\t').count() == 7 && l.ends_with("\"2026-11-28 Wedding/C0002.MP4\"]")), "{tsv}");
}

#[test]
fn several_clips_from_one_are_listed_on_its_result_and_each_recorded() {
    let t = tempfile::tempdir().expect("tmp");
    let lib = t.path();
    std::fs::create_dir_all(lib.join(".siftshot")).expect("state");
    let inputs = clips(&lib.join("2026-11-28"), 2);
    let tool = fake("split");
    let (d, _) = runner::describe(&tool).expect("describe");
    let a = RunArgs { inputs: inputs.clone(), params: d.defaults(), preview: false, out: None };
    let mut seen = vec![];
    let rep = siftshot::tools::run_and_record(&tool, &d, &a, &mut |e| seen.push(e.clone()), &Cancel::new()).expect("run");
    assert_eq!(rep.exit(), Exit::Ok);
    let made = rep.made();
    assert_eq!(made.len(), 2);
    for (m, i) in made.iter().zip(&inputs) {
        assert_eq!(m.outputs.len(), 2);
        assert!(m.outputs.iter().all(|o| Path::new(o).is_file() && !runner::same_file(Path::new(o), i)));
    }
    // A v1 front end that only reads `input`/`output` still sees one result per input.
    assert_eq!(rep.results().len(), 2);
    let links = outputs::load(lib);
    for name in ["C0000_fake1.MP4", "C0000_fake2.MP4", "C0001_fake1.MP4", "C0001_fake2.MP4"] {
        let l = links.get(&format!("2026-11-28/{name}")).unwrap_or_else(|| panic!("{name} recorded: {links:?}"));
        assert_eq!(l.original, format!("2026-11-28/{}.MP4", &name[..5]));
        assert!(l.also.is_empty());
    }
    // New clips beside the originals, nothing else.
    let mut rows: Vec<String> = names(&lib.join("2026-11-28"));
    rows.sort();
    assert_eq!(rows, ["C0000.MP4", "C0000_fake1.MP4", "C0000_fake2.MP4", "C0001.MP4", "C0001_fake1.MP4", "C0001_fake2.MP4"]);
}

#[test]
fn clip_tools_conform_and_a_broken_one_is_caught() {
    let t = tempfile::tempdir().expect("tmp");
    if siftshot::video::ffmpeg().is_none() {
        // The check makes its sample clip with ffmpeg; without one it says so instead of passing.
        let r = check::check(&fake("timeline"), &t.path().join("noff"));
        assert!(!r.ok && r.steps.iter().any(|s| s.name == "sample" && s.detail.contains("ffmpeg")), "{:#?}", r.steps);
        return;
    }
    for flags in ["timeline,slow=150", "split,slow=150"] {
        let r = check::check(&fake(flags), &t.path().join(flags.replace([',', '='], "_")));
        assert!(r.ok, "{flags}: {:#?}", r.steps);
        assert!(r.steps.iter().any(|s| s.name == "never replaces an existing file"), "{flags}: {:#?}", r.steps);
    }
    for (flags, step) in [("timeline,leave-partial,slow=300", "nothing partial left"), ("split,overwrite", "output is a new file")] {
        let r = check::check(&fake(flags), &t.path().join(flags.replace([',', '='], "_")));
        assert!(!r.ok, "{flags} passed");
        assert!(r.steps.iter().any(|s| !s.ok && s.name.starts_with(step)), "{flags}: no failed {step:?} in {:#?}", r.steps);
    }
}

/// The real focalcut (`siftshot tools install focalcut`, or on PATH): its timelines conform. Subject
/// clips need SAM 3 (gated) and aren't part of the check.
#[test]
#[ignore = "needs focalcut: siftshot tools install focalcut"]
fn focalcut_conforms() {
    let tool = siftshot::tools::find("focalcut").expect("focalcut isn't installed");
    let t = tempfile::tempdir().expect("tmp");
    let r = check::check(&tool, t.path());
    assert!(r.ok, "{:#?}", r.steps);
}

/// The real clean-backdrop (installed by `siftshot tools install clean-backdrop`, or on PATH).
#[test]
#[ignore = "needs clean-backdrop and its 973 MB model: siftshot tools install clean-backdrop"]
fn clean_backdrop_conforms() {
    let tool = siftshot::tools::find("clean-backdrop").expect("clean-backdrop isn't installed");
    let t = tempfile::tempdir().expect("tmp");
    let r = check::check(&tool, t.path());
    assert!(r.ok, "{:#?}", r.steps);
}
