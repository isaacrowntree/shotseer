//! `siftshot tools check <tool>`: contract §5. `describe` against the schema; `run --json --preview`
//! on a bundled sample (event stream, exit code, input unchanged, metadata copied); a real run into a
//! scratch folder (outputs never over inputs, never replacing a file); then a cancelled run that must
//! leave nothing partial behind.

use super::contract::{CONTRACT, Event, Exit};
use super::runner::{self, Cancel, Limits, RunArgs};
use super::{Tool, jpeg, schema};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename = "ToolCheckStep")]
pub struct Step {
    pub name: String,
    pub ok: bool,
    /// Why it failed, or what was seen.
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename = "ToolCheck")]
pub struct Report {
    pub tool: String,
    pub version: Option<String>,
    pub ok: bool,
    pub steps: Vec<Step>,
}

impl Report {
    fn step(&mut self, name: &str, ok: bool, detail: impl Into<String>) -> bool {
        self.ok &= ok;
        self.steps.push(Step { name: name.into(), ok, detail: detail.into() });
        ok
    }
}

fn hash(p: &Path) -> Option<[u8; 32]> {
    std::fs::read(p).ok().map(|b| *blake3::hash(&b).as_bytes())
}

/// Files in `dir` (names), sorted.
fn listing(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> =
        std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

/// The event stream's shape: start first, end last, one result or error per input.
fn stream_problems(events: &[Event], inputs: usize) -> Vec<String> {
    let mut p = vec![];
    if !matches!(events.first(), Some(Event::Start { .. })) {
        p.push("the first event isn't start".to_string());
    }
    if !matches!(events.last(), Some(Event::End { .. })) {
        p.push("the last event isn't end".to_string());
    }
    let per_input = events.iter().filter(|e| matches!(e, Event::Result { .. } | Event::Error { input: Some(_), .. })).count();
    if per_input != inputs {
        p.push(format!("{per_input} result/error events for {inputs} inputs"));
    }
    if let Some(Event::End { ok, failed, .. }) = events.last() {
        let results = events.iter().filter(|e| matches!(e, Event::Result { .. })).count() as u32;
        if *ok != results {
            p.push(format!("end says ok {ok} but there were {results} results"));
        }
        let _ = failed;
    }
    p
}

/// Run the conformance check in `scratch` (made and removed by the caller).
pub fn check(tool: &Tool, scratch: &Path) -> Report {
    let mut r = Report { tool: tool.id.clone(), version: None, ok: true, steps: vec![] };

    // 1. describe
    let t0 = std::time::Instant::now();
    let (d, raw) = match runner::describe(tool) {
        Ok(x) => x,
        Err(e) => {
            r.step("describe", false, format!("{e:#}"));
            return r;
        }
    };
    let took = t0.elapsed();
    r.version = Some(d.version.clone());
    let errs = schema::validate_describe(&raw);
    r.step(
        "describe matches the schema",
        errs.is_empty(),
        if errs.is_empty() { format!("{} {}", d.id, d.version) } else { errs.join("; ") },
    );
    r.step(
        "describe is quick",
        took < Duration::from_secs(5),
        format!("{} ms{}", took.as_millis(), if took > Duration::from_secs(1) { " (the contract asks for under a second)" } else { "" }),
    );
    if d.contract != CONTRACT {
        r.step("contract version", false, format!("the tool speaks contract {}, this Siftshot {CONTRACT}", d.contract));
        return r;
    }
    let drawable = d.controls().len();
    let declared = d.params.get("properties").and_then(|p| p.as_object()).map_or(0, |o| o.len());
    r.step("every parameter can be drawn", drawable == declared, format!("{drawable} of {declared}"));
    if let Some(why) = d.cant_run_here() {
        r.step("can run here", false, why);
        return r;
    }
    if !d.inputs.kinds.iter().any(|k| k == "photo")
        || !(d.inputs.formats.is_empty() || d.inputs.formats.iter().any(|f| f == "jpg" || f == "jpeg"))
    {
        r.step(
            "takes a JPEG photo",
            false,
            "the bundled sample is a JPEG photo; this tool doesn't take one, so run and cancel weren't checked",
        );
        return r;
    }

    // 2. preview on the sample
    let input_dir = scratch.join("in");
    let out_dir = scratch.join("out");
    if let Err(e) = std::fs::create_dir_all(&input_dir).and_then(|_| std::fs::create_dir_all(&out_dir)) {
        r.step("scratch folder", false, e.to_string());
        return r;
    }
    let sample = input_dir.join("sample.jpg");
    match jpeg::sample().map_err(|e| e.to_string()).and_then(|b| std::fs::write(&sample, b).map_err(|e| e.to_string())) {
        Ok(()) => {}
        Err(e) => {
            r.step("sample", false, e);
            return r;
        }
    }
    let before = hash(&sample);
    let params = d.defaults();
    let limits = Limits { idle: Duration::from_secs(15 * 60), grace: Duration::from_secs(20) };
    if d.preview.supported {
        let a = RunArgs { inputs: vec![sample.clone()], params: params.clone(), preview: true, out: None };
        match runner::run(tool, &a, &mut |_| {}, &Cancel::new(), limits) {
            Err(e) => {
                r.step("preview run", false, format!("{e:#}"));
            }
            Ok(rep) => {
                r.step(
                    "preview exit code",
                    rep.exit() == Exit::Ok,
                    format!("{:?}{}", rep.exit(), rep.problem().map(|p| format!(": {p}")).unwrap_or_default()),
                );
                let sp = stream_problems(&rep.events, 1);
                r.step(
                    "preview events",
                    sp.is_empty() && rep.stray.is_empty(),
                    if sp.is_empty() && rep.stray.is_empty() {
                        "start … result … end".into()
                    } else {
                        [sp, rep.stray.iter().map(|s| format!("not JSON: {s}")).collect()].concat().join("; ")
                    },
                );
                if let Some((_, out)) = rep.results().first() {
                    let out = PathBuf::from(out);
                    r.step("preview isn't next to the photo", out.parent() != sample.parent(), out.display().to_string());
                    if let Some(max) = d.preview.max_edge
                        && let Ok(dim) = image::image_dimensions(&out)
                    {
                        r.step("preview size", dim.0.max(dim.1) <= max, format!("{}×{} (max edge {max})", dim.0, dim.1));
                    }
                    metadata_steps(&mut r, &out, "preview");
                    let _ = std::fs::remove_file(&out);
                }
            }
        }
        r.step("input unchanged after preview", hash(&sample) == before, "");
    }

    // 3. a real run into a scratch folder that already has a file with the output's name
    let taken = d.outputs.suffix.is_empty().then(String::new).unwrap_or_else(|| format!("sample{}.jpg", d.outputs.suffix));
    if !taken.is_empty() {
        let _ = std::fs::write(input_dir.join(&taken), b"someone else's file");
    }
    let a = RunArgs { inputs: vec![sample.clone()], params: params.clone(), preview: false, out: None };
    match runner::run(tool, &a, &mut |_| {}, &Cancel::new(), limits) {
        Err(e) => {
            r.step("run", false, format!("{e:#}"));
        }
        Ok(rep) => {
            r.step(
                "run exit code",
                rep.exit() == Exit::Ok,
                format!("{:?}{}", rep.exit(), rep.problem().map(|p| format!(": {p}")).unwrap_or_default()),
            );
            let sp = stream_problems(&rep.events, 1);
            r.step(
                "run events",
                sp.is_empty() && rep.stray.is_empty(),
                if sp.is_empty() { "start … result … end".to_string() } else { sp.join("; ") },
            );
            if let Some((_, out)) = rep.results().first() {
                let out = PathBuf::from(out);
                r.step("output is a new file", !runner::same_file(&out, &sample) && out.is_file(), out.display().to_string());
                if !taken.is_empty() {
                    let kept = std::fs::read(input_dir.join(&taken)).is_ok_and(|b| b == b"someone else's file");
                    r.step(
                        "never replaces an existing file",
                        kept,
                        if kept {
                            format!("{taken} kept; wrote {}", out.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default())
                        } else {
                            format!("{taken} was replaced")
                        },
                    );
                }
                metadata_steps(&mut r, &out, "output");
            }
            r.step("input unchanged after run", hash(&sample) == before, "");
        }
    }

    // 4. cancel: several copies, stop after the first sign of work, nothing partial left in --out
    let many: Vec<PathBuf> = (0..6)
        .map(|i| {
            let p = input_dir.join(format!("copy{i}.jpg"));
            let _ = std::fs::copy(&sample, &p);
            p
        })
        .collect();
    let cancel = Cancel::new();
    let c2 = cancel.clone();
    let a = RunArgs { inputs: many.clone(), params, preview: false, out: Some(out_dir.clone()) };
    let res = runner::run(
        tool,
        &a,
        &mut |e| {
            if matches!(e, Event::Progress { .. } | Event::Result { .. }) {
                c2.cancel();
            }
        },
        &cancel,
        limits,
    );
    match res {
        Err(e) => {
            r.step("cancel", false, format!("{e:#}"));
        }
        Ok(rep) => {
            let finished = rep.results().len();
            if rep.exit() == Exit::Ok && finished == many.len() {
                r.step("cancel", true, "finished every photo before the cancel landed (not conclusive)");
            } else {
                r.step(
                    "cancel exit code",
                    rep.exit() == Exit::Cancelled && !rep.killed,
                    format!("{:?}{}", rep.exit(), if rep.killed { " (ignored the signal and was killed)" } else { "" }),
                );
                r.step(
                    "cancel ends with end",
                    matches!(rep.events.last(), Some(Event::End { cancelled: true, .. }) | Some(Event::End { .. })),
                    format!("{:?}", rep.events.last()),
                );
            }
            let named: Vec<String> =
                rep.results().iter().filter_map(|(_, o)| Path::new(o).file_name().map(|f| f.to_string_lossy().into_owned())).collect();
            let left: Vec<String> = listing(&out_dir).into_iter().filter(|f| !named.contains(f)).collect();
            r.step(
                "nothing partial left",
                left.is_empty(),
                if left.is_empty() { format!("{finished} finished outputs only") } else { format!("left behind: {}", left.join(", ")) },
            );
        }
    }
    r
}

fn metadata_steps(r: &mut Report, out: &Path, what: &str) {
    let Ok(b) = std::fs::read(out) else {
        r.step(&format!("{what} readable"), false, out.display().to_string());
        return;
    };
    if jpeg::segments(&b).is_empty() && !b.starts_with(&[0xFF, 0xD8]) {
        r.step(&format!("{what} metadata"), true, "not a JPEG: metadata not checked");
        return;
    }
    let make = jpeg::exif(&b).and_then(|e| jpeg::exif_make(&e));
    r.step(
        &format!("{what} keeps EXIF"),
        make.as_deref() == Some("SiftshotCheck"),
        format!("Make: {}", make.as_deref().unwrap_or("missing")),
    );
    r.step(&format!("{what} keeps the ICC profile"), jpeg::icc(&b) == Some(jpeg::tiny_icc()), "");
    let x = jpeg::xmp(&b).unwrap_or_default();
    r.step(
        &format!("{what} names the tool (xmp:CreatorTool)"),
        x.contains("CreatorTool"),
        if x.contains("CreatorTool") { "" } else { "no xmp:CreatorTool" },
    );
}
