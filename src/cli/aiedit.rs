//! Editing as an agent (ADR 0019 addendum, stream AIEDIT): `look` (small rendered previews of the
//! current edit, cropped, with subjects and stats, for an agent to view), `suggest-edit` (store the
//! colour/subject half of an edit with a reason; `--auto` computes one), `render --suggested` (check
//! it), `suggestions`, `apply-suggestion`, `dismiss-suggestion`, `subjects` (marked by hand).

use crate::cli::out::{self, Code, fail, fail_hint, say};
use anyhow::Result;
use schemars::JsonSchema;
use serde::Serialize;
use siftshot::develop::autoface::{self, Check};
use siftshot::develop::grade::Ellipse;
use siftshot::develop::subjects::{self, Subject};
use siftshot::develop::suggest::{self, FaceBox, Look, Stats, SuggestionStatus};
use siftshot::develop::{Edit, Geometry};
use std::path::{Path, PathBuf};

/// `look --json`: each frame as it looks now.
#[derive(Serialize, JsonSchema)]
pub struct LookOut {
    /// The folder the previews were written to.
    pub dir: PathBuf,
    pub frames: Vec<LookFrame>,
    /// With --check: the frames whose check failed (a face may be missed, or a keep-out is off),
    /// the only ones that need a human look.
    pub needs_look: Vec<PathBuf>,
}

#[derive(Serialize, JsonSchema)]
pub struct LookFrame {
    /// The photo (the shot's key file: a RAW+JPEG pair's RAW).
    pub file: PathBuf,
    /// The rendered preview (JPEG): the effective edit, cropped.
    pub preview: PathBuf,
    pub width: u32,
    pub height: u32,
    /// The owner's crop and straighten (never changed by a suggestion).
    pub geometry: Geometry,
    /// The effective edit (Siftshot's, else Lightroom's read back).
    #[schemars(with = "serde_json::Value")]
    pub edit: Edit,
    /// The subjects, in the preview's coordinates (x, y fractions; r a share of the long edge): the
    /// owner's marks when `subjects_marked`, else circles round the detected faces.
    pub subjects: Vec<Subject>,
    /// The subjects were marked by the owner (they win over detected faces).
    pub subjects_marked: bool,
    /// Faces detected (Apple Vision on macOS, YuNet elsewhere), boxes in the preview's coordinates.
    pub faces: Vec<FaceBox>,
    pub stats: Stats,
    /// The face keep-outs (Pop and Sheen leave them as shot) in the preview's coordinates, for
    /// convenience: the edit keeps them in the upright photo (`edit.mask.keepouts`).
    pub keepouts: Vec<Ellipse>,
    /// The photo's suggestion, if any (and whether a crop changed since made it stale).
    pub suggestion: Option<SuggestionStatus>,
    /// With --check: the keep-out check of what the owner would see (the suggestion when there is
    /// a fresh one, else the edit).
    pub check: Option<Check>,
}

/// `suggest-edit --json`.
#[derive(Serialize, JsonSchema)]
pub struct SuggestOut {
    pub file: PathBuf,
    /// The look stored (or that would be, with --dry-run): the colour/subject half of the edit.
    pub look: Look,
    pub reason: String,
    /// "agent" (--params) or "auto" (--auto alone).
    pub by: String,
    /// The look's face keep-outs in the cropped output now, for convenience (stored in the upright
    /// photo: `look.mask.keepouts`; `mask.faces` an agent sends are moved there).
    pub keepouts: Vec<Ellipse>,
    /// The keep-out check of the look on this photo, after the fix (null with --no-check).
    pub check: Option<Check>,
    /// What the fix did (on by default; --no-fix): keep-outs added round heads the check found
    /// changing, or grown where one was too small; centres and radii in the cropped output.
    pub fixed: Vec<autoface::Fixed>,
    /// In a mask that follows the people: who the lift follows, and why (the subjects and their
    /// partners lifted, the crowd left in the falloff), at a point on each in the cropped output.
    /// Override with `--params '{"people":[{"at":[x,y],"role":"subject|partner|crowd"}]}'`.
    pub people: Vec<PersonOut>,
    pub dry_run: bool,
}

/// A person's role in `suggest-edit --json`.
#[derive(Serialize, JsonSchema)]
pub struct PersonOut {
    /// A point on them, fractions of the cropped output.
    pub at: [f32; 2],
    pub role: siftshot::develop::people::LiftRole,
    /// Why ("the best score: salient, near, large", "joined to a subject…", "set by --params").
    pub why: String,
}

/// `render --json`.
#[derive(Serialize, JsonSchema)]
pub struct RenderOut {
    pub file: PathBuf,
    pub out: PathBuf,
    pub width: u32,
    pub height: u32,
    /// Rendered with the photo's suggestion applied.
    pub suggested: bool,
    pub stats: Stats,
    /// The face keep-outs in the rendered frame's coordinates.
    pub keepouts: Vec<Ellipse>,
    /// The keep-out check (with --suggested, or --check).
    pub check: Option<Check>,
}

/// `migrate-keepouts --json`.
#[derive(Serialize, JsonSchema)]
pub struct MigrateOut {
    /// Edits whose output-frame keep-outs were moved into the upright photo (or would be).
    pub done: Vec<DoneRow>,
    pub dry_run: bool,
}

/// `suggestions --json`.
#[derive(Serialize, JsonSchema)]
pub struct SuggestionsOut {
    pub suggestions: Vec<SuggestionRow>,
}

#[derive(Serialize, JsonSchema)]
pub struct SuggestionRow {
    pub file: PathBuf,
    #[serde(flatten)]
    pub status: SuggestionStatus,
}

/// `apply-suggestion --json` and `dismiss-suggestion --json`.
#[derive(Serialize, JsonSchema)]
pub struct ApplyOut {
    /// Applied (or dismissed), with what changed in words.
    pub done: Vec<DoneRow>,
    /// Left alone, with why (stale, none).
    pub skipped: Vec<SkippedRow>,
    pub dry_run: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct DoneRow {
    pub file: PathBuf,
    pub what: String,
}

#[derive(Serialize, JsonSchema)]
pub struct SkippedRow {
    pub file: PathBuf,
    pub why: String,
}

/// `subjects --json`.
#[derive(Serialize, JsonSchema)]
pub struct SubjectsOut {
    pub file: PathBuf,
    /// The owner's subjects in the cropped output now (x, y fractions; r a share of its long edge).
    pub subjects: Vec<Subject>,
    /// They were set by this run (or would be, with --dry-run).
    pub set: bool,
    pub dry_run: bool,
}

fn there(f: &Path) -> Result<()> {
    if !f.is_file() {
        return Err(fail(Code::NotFound, format!("{} isn't there", f.display())));
    }
    if siftshot::library::root_of(f).is_none() {
        return Err(fail(Code::NotALibrary, format!("{} isn't in a Siftshot library", f.display())));
    }
    Ok(())
}

/// The photos a DAY folder or PHOTO list names: a folder's shots (by their key file; `picks` keeps
/// only your picks), files as given (by their shot's key).
fn photos(targets: &[PathBuf], picks: bool) -> Result<Vec<PathBuf>> {
    let mut out = vec![];
    for t in targets {
        if t.is_dir() {
            let mut shots = siftshot::browse::shots_in(t);
            siftshot::browse::fill_marks(&mut shots);
            for s in shots {
                if s.kind == "video" || (picks && s.flag.as_deref() != Some("pick")) {
                    continue;
                }
                out.push(siftshot::develop::edit_key(Path::new(&s.thumb)));
            }
        } else {
            there(t)?;
            let k = siftshot::develop::edit_key(t);
            if picks
                && siftshot::library::root_of(&k).is_some_and(|r| {
                    let rel = k.strip_prefix(&r).map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default();
                    siftshot::library::load_flags(&r).get(&rel).map(String::as_str) != Some("pick")
                })
            {
                continue;
            }
            out.push(k);
        }
    }
    out.dedup();
    Ok(out)
}

/// Each photo's faces from the cull's cache (measured now where missing): its main faces (the
/// subjects' circles) and all of them (for keep-outs); none with face checks off
/// (`SIFTSHOT_FACES=off`) or without an engine.
fn faces(paths: &[PathBuf], engine: Option<&siftshot::faces::Engine>) -> Vec<(Vec<siftshot::faces::Face>, Vec<siftshot::faces::Face>)> {
    let Some(engine) = engine else { return vec![(vec![], vec![]); paths.len()] };
    let mut cache = siftshot::cull::Cache::load();
    let sig = siftshot::cull::measure_all_with(paths, &mut cache, Some(engine));
    cache.save();
    sig.into_iter()
        .map(|s| {
            let Some(s) = s else { return (vec![], vec![]) };
            let Some(set) = s.faces else { return (vec![], vec![]) };
            let main = siftshot::faces::main_faces(&set.faces, s.aspect);
            let m = if main.is_empty() { set.faces.clone() } else { main.into_iter().map(|i| set.faces[i].clone()).collect() };
            (m, set.faces)
        })
        .collect()
}

/// An edit's keep-outs in its cropped output.
fn keepouts_out(file: &Path, e: &Edit) -> Vec<Ellipse> {
    let a = subjects::aspect_of(file).unwrap_or(1.5);
    siftshot::develop::keepout::in_output(e, a)
}

/// The keep-out check of `edit` on `file` (heads found in it, the cull's faces among them).
fn check_of(file: &Path, edit: &Edit, all: &[siftshot::faces::Face], engine: Option<&siftshot::faces::Engine>) -> Option<Check> {
    let found = autoface::detect(file, edit, all, engine)?;
    autoface::check(file, edit, &found)
}

/// A check in a line for people.
fn said(c: &Check) -> String {
    match &c.why {
        Some(w) => format!("check: needs a look: {w}"),
        None => format!("check: ok (faces changed {:.1}% at most)", c.worst),
    }
}

/// A person's role sent in `--params` (`people`), at a point in the cropped output.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SentPerson {
    at: [f32; 2],
    role: siftshot::develop::people::LiftRole,
}

/// A point of the upright photo in an edit's cropped output.
fn to_output(e: &Edit, aspect: f32, at: [f32; 2]) -> [f32; 2] {
    let p = Ellipse { cx: at[0], cy: at[1], rx: 0.01, ry: 0.01, feather: 0.0, angle: 0.0 };
    let o = siftshot::develop::keepout::to_output(&p, e.quarter, &e.geometry_of(), aspect);
    [o.cx, o.cy]
}

fn stem(f: &Path) -> String {
    f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "photo".into())
}

pub fn look(targets: Vec<PathBuf>, picks: bool, size: u32, out_dir: Option<PathBuf>, check: bool) -> Result<()> {
    let files = photos(&targets, picks)?;
    if files.is_empty() {
        return Err(fail_hint(
            Code::NotFound,
            "no photos to look at",
            if picks { "No picks there: flag some, or drop --picks." } else { "Name a day folder or photos." },
        ));
    }
    let dir = out_dir.unwrap_or_else(|| std::env::temp_dir().join(format!("siftshot-look-{}", chrono::Utc::now().format("%Y%m%d-%H%M%S"))));
    std::fs::create_dir_all(&dir)?;
    let size = size.clamp(128, 4096);
    let engine = siftshot::faces::Engine::load();
    let found = faces(&files, engine.as_ref());
    let mut frames = vec![];
    for (i, (f, (fc, all))) in files.iter().zip(&found).enumerate() {
        out::progress(&format!("looking {}/{}: {}", i + 1, files.len(), f.display()));
        let Some(s) = suggest::see(f, fc, size) else {
            tracing::warn!("couldn't render {}", f.display());
            continue;
        };
        let suggestion = suggest::get(f);
        let check = check.then(|| {
            let shown = match &suggestion {
                Some(st) if !st.stale => st.suggestion.look.onto(&s.edit),
                _ => s.edit.clone(),
            };
            check_of(f, &shown, all, engine.as_ref())
        });
        let preview = dir.join(format!("{}.jpg", stem(f)));
        std::fs::write(&preview, siftshot::preview::encode_jpeg(&s.image, 85).ok_or_else(|| anyhow::anyhow!("couldn't encode"))?)?;
        let keepouts = keepouts_out(f, &s.edit);
        frames.push(LookFrame {
            file: f.clone(),
            preview,
            width: s.image.width(),
            height: s.image.height(),
            geometry: s.edit.geometry_of(),
            edit: s.edit,
            subjects: s.subjects,
            subjects_marked: s.marked,
            faces: s.faces,
            stats: s.stats,
            keepouts,
            suggestion,
            check: check.flatten(),
        });
    }
    out::end_progress();
    let needs_look: Vec<PathBuf> = frames.iter().filter(|f| f.check.as_ref().is_some_and(|c| !c.ok)).map(|f| f.file.clone()).collect();
    if out::json() {
        return out::emit("look", &LookOut { dir, frames, needs_look });
    }
    if check {
        // The summary: only the frames that need a human look.
        let checked = frames.iter().filter(|f| f.check.is_some()).count();
        println!("checked {checked} frame(s): {} need a look", needs_look.len());
        for f in frames.iter().filter(|f| f.check.as_ref().is_some_and(|c| !c.ok)) {
            println!("  {}: {}", f.file.display(), f.check.as_ref().and_then(|c| c.why.clone()).unwrap_or_default());
        }
        return Ok(());
    }
    println!("previews in {}", dir.display());
    for fr in &frames {
        let subj = if fr.subjects_marked { format!("{} marked", fr.subjects.len()) } else { format!("{} faces", fr.faces.len()) };
        let sug = match &fr.suggestion {
            Some(s) if s.stale => " · suggestion (stale)".to_string(),
            Some(s) => format!(" · suggestion: {}", s.suggestion.reason),
            None => String::new(),
        };
        println!("{}  {}×{}  {subj}  median {:.2}{sug}", fr.preview.display(), fr.width, fr.height, fr.stats.median);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments, reason = "one per flag of the command")]
pub fn suggest_edit(
    file: PathBuf,
    params: Option<String>,
    auto: bool,
    style: suggest::Style,
    reason: Option<String>,
    check: bool,
    fix: bool,
    dry_run: bool,
    yes: bool,
) -> Result<()> {
    there(&file)?;
    let file = siftshot::develop::edit_key(&file);
    if params.is_none() && !auto {
        return Err(fail_hint(
            Code::Usage,
            "nothing to suggest",
            "Pass --params '<json>' (the look's fields), --auto, or both (--auto, then your changes).",
        ));
    }
    let now = siftshot::develop::effective_edit(&file);
    let (mut look, mut why) = (Look::of(&now), String::new());
    let engine = siftshot::faces::Engine::load();
    let (fc, all) =
        if auto || check { faces(std::slice::from_ref(&file), engine.as_ref()).pop().unwrap_or_default() } else { (vec![], vec![]) };
    if auto {
        (look, why) = suggest::auto_styled(&file, &fc, &all, style, engine.as_ref())
            .ok_or_else(|| fail(Code::Failed, format!("couldn't render {}", file.display())))?;
    }
    // Keep-outs and people sent in the cropped output (`keepouts`, `people` at the top level).
    let (mut sent_keepouts, mut sent_people): (Option<Vec<Ellipse>>, Option<Vec<SentPerson>>) = (None, None);
    if let Some(p) = &params {
        let mut v: serde_json::Value = serde_json::from_str(p).map_err(|e| fail(Code::Usage, format!("--params isn't JSON: {e}")))?;
        if let Some(o) = v.as_object_mut() {
            if let Some(mut k) = o.remove("keepouts") {
                // A keep-out's own feather when none is given (the club look's 0.25), not a mask's 0.6.
                for e in k.as_array_mut().into_iter().flatten() {
                    if let Some(m) = e.as_object_mut() {
                        m.entry("feather").or_insert(serde_json::json!(0.25));
                    }
                }
                sent_keepouts = Some(serde_json::from_value(k).map_err(|e| {
                    fail_hint(Code::Usage, format!("keepouts: {e}"), r#""keepouts": [{"cx":0.6,"cy":0.3,"rx":0.06,"ry":0.06}] in the cropped frame (radii as shares of its long edge); [] removes them all"#)
                })?);
            }
            if let Some(k) = o.remove("people") {
                sent_people = Some(serde_json::from_value(k).map_err(|e| {
                    fail_hint(Code::Usage, format!("people: {e}"), r#""people": [{"at":[0.4,0.6],"role":"subject"},{"at":[0.1,0.5],"role":"crowd"}] in the cropped frame; role subject, partner or crowd"#)
                })?);
            }
        }
        look = Look::overlay(&look, &v).map_err(|e| fail_hint(Code::Usage, format!("{e:#}"), "Fields: exposure, contrast, highlights, shadows, blacks, rolloff, temp, tint, vibrance, saturation, purple_sat, purple_lum, skin_lum, mask {ellipses: [{cx, cy, rx, ry, feather}], ev, subject: ellipses|people}, keepouts [{cx, cy, rx, ry}] (faces Pop and Sheen leave alone, in the cropped frame: the whole list), people [{at: [x, y], role: subject|partner|crowd}] (who a people mask lifts, in the cropped frame), pop, sheen, mist, halation (0…100: local contrast inside the mask; sheen on long hair only; mist a Black Pro-Mist over the whole frame; halation a warm red fringe around the brightest lights). Never crop or angle."))?;
    }
    let reason = match (reason, auto) {
        (Some(r), _) if !r.trim().is_empty() => r,
        (_, true) => why,
        _ => return Err(fail_hint(Code::Usage, "a suggestion needs a reason", "Pass --reason 'what and why, in a few words'.")),
    };
    let by = if params.is_some() { "agent" } else { "auto" };
    // Keep-outs sent in the cropped output (legacy `mask.faces`, once) move into the upright photo.
    let mut look = suggest::normalize(&file, &look);
    let aspect = subjects::aspect_of(&file).unwrap_or(1.5);
    let g = now.geometry_of();
    let to_upright = |x: f32, y: f32| {
        let e = Ellipse { cx: x, cy: y, rx: 0.01, ry: 0.01, feather: 0.0, angle: 0.0 };
        let k = siftshot::develop::keepout::to_source(&e, now.quarter, &g, aspect);
        [k.cx, k.cy]
    };
    if let (Some(k), Some(m)) = (&sent_keepouts, look.mask.as_mut()) {
        m.keepouts = k.iter().map(|e| siftshot::develop::keepout::to_source(e, now.quarter, &g, aspect)).collect();
        m.faces.clear();
    }
    // Who a people mask lifts: as sent, else decided (`develop::people`).
    let mut people_out: Vec<PersonOut> = vec![];
    if let Some(sent) = &sent_people
        && let Some(m) = look.mask.as_mut()
    {
        m.people = sent.iter().map(|p| siftshot::develop::people::PersonRole { at: to_upright(p.at[0], p.at[1]), role: p.role }).collect();
        people_out = sent.iter().map(|p| PersonOut { at: p.at, role: p.role, why: "set by --params".into() }).collect();
    } else if look.mask.as_ref().is_some_and(|m| m.subject == siftshot::develop::grade::SubjectShape::People && m.people.is_empty())
        && let Some(roles) = siftshot::develop::people::roles_for(&file, &look.onto(&now), engine.as_ref())
        && let Some(m) = look.mask.as_mut()
    {
        m.people = roles.iter().map(|d| siftshot::develop::people::PersonRole { at: d.at, role: d.role }).collect();
        people_out = roles.into_iter().map(|d| PersonOut { at: to_output(&now, aspect, d.at), role: d.role, why: d.why }).collect();
    }
    let mut edit = look.onto(&now);
    let mut fixed = vec![];
    let checked = if check {
        match autoface::detect(&file, &edit, &all, engine.as_ref()) {
            Some(found) if fix => {
                let f = autoface::fix(&file, &edit, &found);
                fixed = f.fixed;
                if !fixed.is_empty() {
                    edit = f.edit;
                    look = Look::of(&edit);
                }
                f.check
            }
            Some(found) => autoface::check(&file, &edit, &found),
            None => None,
        }
    } else {
        None
    };
    if !dry_run {
        out::confirm(&format!("Store a suggested edit for {}?", file.display()), yes)?;
        suggest::suggest(&file, &look, &reason, by)?;
    }
    say!("{}{}: {reason}", file.display(), if dry_run { " (dry run)" } else { "" });
    for f in &fixed {
        say!("fixed: {} at ({:.2}, {:.2}), radius {:.3}", f.why, f.at[0], f.at[1], f.size[0].max(f.size[1]));
    }
    for p in people_out.iter().filter(|p| p.role != siftshot::develop::people::LiftRole::Crowd) {
        say!("lifts the {} at ({:.2}, {:.2}): {}", format!("{:?}", p.role).to_lowercase(), p.at[0], p.at[1], p.why);
    }
    if let Some(c) = &checked {
        say!("{}", said(c));
    }
    if out::json() {
        let keepouts = keepouts_out(&file, &edit);
        out::emit(
            "suggest-edit",
            &SuggestOut { file, look, reason, by: by.into(), keepouts, check: checked, fixed, people: people_out, dry_run },
        )?;
    }
    Ok(())
}

pub fn render(file: PathBuf, suggested: bool, out_file: PathBuf, size: u32, camera_picture: bool, check: bool) -> Result<()> {
    there(&file)?;
    if camera_picture {
        // SAFETY: set once, before any other thread of this one-command process reads the environment.
        unsafe { std::env::set_var("SIFTSHOT_RAW_DEVELOP", "0") };
    }
    let file = siftshot::develop::edit_key(&file);
    let edit = if suggested {
        suggest::preview(&file).ok_or_else(|| {
            fail_hint(Code::NotFound, format!("{} has no suggestion", file.display()), "Store one with suggest-edit first.")
        })?
    } else {
        siftshot::develop::effective_edit(&file)
    };
    let s = suggest::see_with(&file, &edit, &[], size.clamp(128, 8192))
        .ok_or_else(|| fail(Code::Failed, format!("couldn't render {}", file.display())))?;
    if let Some(d) = out_file.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(&out_file, siftshot::preview::encode_jpeg(&s.image, 88).ok_or_else(|| anyhow::anyhow!("couldn't encode"))?)?;
    say!("{}", out_file.display());
    let checked = if suggested || check {
        let engine = siftshot::faces::Engine::load();
        let (_, all) = faces(std::slice::from_ref(&file), engine.as_ref()).pop().unwrap_or_default();
        check_of(&file, &edit, &all, engine.as_ref())
    } else {
        None
    };
    if let Some(c) = &checked {
        say!("{}", said(c));
    }
    if out::json() {
        let keepouts = keepouts_out(&file, &edit);
        out::emit(
            "render",
            &RenderOut {
                file,
                out: out_file,
                width: s.image.width(),
                height: s.image.height(),
                suggested,
                stats: s.stats,
                keepouts,
                check: checked,
            },
        )?;
    }
    Ok(())
}

pub fn suggestions(day: PathBuf) -> Result<()> {
    if !day.is_dir() {
        return Err(fail(Code::NotFound, format!("{} isn't a folder", day.display())));
    }
    if siftshot::library::root_of(&day.join("x")).is_none() {
        return Err(fail(Code::NotALibrary, format!("{} isn't in a Siftshot library", day.display())));
    }
    let rows: Vec<SuggestionRow> = suggest::in_folder(&day).into_iter().map(|(file, status)| SuggestionRow { file, status }).collect();
    if out::json() {
        return out::emit("suggestions", &SuggestionsOut { suggestions: rows });
    }
    if rows.is_empty() {
        println!("no suggestions");
    }
    for r in &rows {
        println!(
            "{}{}: {}",
            r.file.display(),
            if r.status.stale { " (stale: the crop changed since)" } else { "" },
            r.status.suggestion.reason
        );
    }
    Ok(())
}

/// The photos `apply-suggestion`/`dismiss-suggestion` act on: those named, or every one with a
/// suggestion in `--day`.
fn targets(files: Vec<PathBuf>, day: Option<PathBuf>) -> Result<Vec<PathBuf>> {
    match day {
        Some(d) if d.is_dir() => Ok(suggest::in_folder(&d).into_iter().map(|(f, _)| f).collect()),
        Some(d) => Err(fail(Code::NotFound, format!("{} isn't a folder", d.display()))),
        None if files.is_empty() => Err(fail_hint(Code::Usage, "no photos named", "Name photos, or --day DAY.")),
        None => files.iter().map(|f| there(f).map(|_| siftshot::develop::edit_key(f))).collect(),
    }
}

pub fn apply_suggestion(files: Vec<PathBuf>, day: Option<PathBuf>, dry_run: bool, yes: bool) -> Result<()> {
    let files = targets(files, day)?;
    let (mut done, mut skipped) = (vec![], vec![]);
    let ready: Vec<&PathBuf> = files
        .iter()
        .filter(|f| match suggest::get(f) {
            None => {
                skipped.push(SkippedRow { file: (*f).clone(), why: "no suggestion".into() });
                false
            }
            Some(s) if s.stale => {
                skipped.push(SkippedRow { file: (*f).clone(), why: "stale: the crop or straighten changed since it was made".into() });
                false
            }
            Some(_) => true,
        })
        .collect();
    if !dry_run && !ready.is_empty() {
        out::confirm(&format!("Apply {} suggested edit(s)?", ready.len()), yes)?;
    }
    for f in ready {
        if dry_run {
            let now = siftshot::develop::effective_edit(f);
            if let Some(st) = suggest::get(f) {
                done.push(DoneRow { file: f.clone(), what: siftshot::develop::history::describe(&now, &st.suggestion.look.onto(&now)) });
            }
            continue;
        }
        match suggest::apply(f) {
            Ok(a) => done.push(DoneRow { file: f.clone(), what: a.what }),
            Err(e) => skipped.push(SkippedRow { file: f.clone(), why: format!("{e:#}") }),
        }
    }
    for d in &done {
        say!("{}{}: {}", d.file.display(), if dry_run { " (dry run)" } else { "" }, d.what);
    }
    for s in &skipped {
        say!("{}: skipped, {}", s.file.display(), s.why);
    }
    if out::json() {
        out::emit("apply-suggestion", &ApplyOut { done, skipped, dry_run })?;
    }
    Ok(())
}

pub fn dismiss_suggestion(files: Vec<PathBuf>, day: Option<PathBuf>, dry_run: bool) -> Result<()> {
    let files = targets(files, day)?;
    let (mut done, mut skipped) = (vec![], vec![]);
    for f in files {
        let has = suggest::get(&f).is_some();
        if !has {
            skipped.push(SkippedRow { file: f, why: "no suggestion".into() });
            continue;
        }
        if !dry_run {
            suggest::dismiss(&f)?;
        }
        done.push(DoneRow { file: f, what: "dismissed".into() });
    }
    for d in &done {
        say!("{}{}: dismissed", d.file.display(), if dry_run { " (dry run)" } else { "" });
    }
    if out::json() {
        out::emit("dismiss-suggestion", &ApplyOut { done, skipped, dry_run })?;
    }
    Ok(())
}

pub fn subjects(file: PathBuf, set: Option<String>, dry_run: bool, yes: bool) -> Result<()> {
    there(&file)?;
    let file = siftshot::develop::edit_key(&file);
    let mut list = subjects::get(&file);
    let changing = set.is_some();
    if let Some(j) = set {
        let given: Vec<Subject> = serde_json::from_str(&j).map_err(|e| {
            fail_hint(
                Code::Usage,
                format!("--set isn't a list of subjects: {e}"),
                r#"--set '[{"x":0.4,"y":0.5,"r":0.1}]' (x, y fractions of the cropped frame; r a share of its long edge); '[]' clears."#,
            )
        })?;
        if dry_run {
            list = given;
        } else {
            out::confirm(&format!("Set {} subject(s) on {}?", given.len(), file.display()), yes)?;
            list = subjects::set(&file, &given, None)?;
        }
    }
    if out::json() {
        return out::emit("subjects", &SubjectsOut { file, subjects: list, set: changing, dry_run });
    }
    if list.is_empty() {
        println!("no subjects marked");
    }
    for (i, s) in list.iter().enumerate() {
        println!("#{} at {:.3}, {:.3}  radius {:.3}", i + 1, s.x, s.y, s.r);
    }
    Ok(())
}

/// `migrate-keepouts`: the edits of the named photos (or a day folder's) whose face keep-outs are
/// still in the cropped output's coordinates (made before stream AUTOFACE) get them moved into the
/// upright photo through the edit's own geometry: the render is unchanged, and a later turn or crop
/// keeps them on the faces. (Reading an edit does this in memory already; this writes it.)
pub fn migrate_keepouts(targets: Vec<PathBuf>, dry_run: bool, yes: bool) -> Result<()> {
    let files = photos(&targets, false)?;
    let todo: Vec<(PathBuf, Edit)> = files
        .into_iter()
        .filter_map(|f| {
            let root = siftshot::library::root_of(&f)?;
            let saved = siftshot::develop::edit_in(&siftshot::develop::load_edits(&root), &root, &f)?;
            siftshot::develop::keepout::needs_migration(&saved).then_some((f, saved))
        })
        .collect();
    if !dry_run && !todo.is_empty() {
        out::confirm(&format!("Move the face keep-outs of {} edit(s) into the upright photo?", todo.len()), yes)?;
    }
    let mut done = vec![];
    for (f, saved) in todo {
        let n = saved.mask.as_ref().map_or(0, |m| m.faces.len());
        let what = format!("{n} keep-out(s) moved into the upright photo");
        if !dry_run {
            let moved = siftshot::develop::keepout::migrate_for(&f, saved);
            siftshot::develop::save_edit(&f, &moved)?;
        }
        say!("{}{}: {what}", f.display(), if dry_run { " (dry run)" } else { "" });
        done.push(DoneRow { file: f, what });
    }
    if done.is_empty() {
        say!("nothing to move: every keep-out is already in the upright photo");
    }
    if out::json() {
        out::emit("migrate-keepouts", &MigrateOut { done, dry_run })?;
    }
    Ok(())
}
