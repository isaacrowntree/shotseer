//! Develop: previews of edits, saving them, auto-straighten, export.

use crate::prelude::*;

/// This module's commands, joined with every other module's by `every_command!` in main.rs.
macro_rules! develop_commands {
    ($next:ident $end:ident [$($done:tt)*] $($rest:tt)*) => {
        $next!($end [$($done)*
            develop::develop_preview,
            develop::get_edit,
            develop::edit_origin,
            develop::save_edit,
            develop::auto_straighten,
            develop::export_photos,
            develop::export_cancel,
            develop::export_plan,
            develop::edit_history,
            develop::paste_edit,
            develop::save_edits,
            develop::pick_image,
            develop::dust_photo,
            develop::remove_dust,
            develop::remove_dust_day,
            develop::dust_day,
            develop::dust_body_maps,
            develop::place_spot,
            develop::save_frame,
            develop::get_suggestion,
            develop::apply_suggestion,
            develop::apply_suggestions_day,
            develop::dismiss_suggestion,
            develop::restore_suggestion,
            develop::get_subjects,
            develop::set_subjects,
        ] $($rest)*)
    };
}
pub(crate) use develop_commands;

// ---------- develop ----------

/// The photos last previewed, newest last: path and decoded pixels (as stored, with their
/// orientation; a raw's half-size develop, ADR 0023), so slider moves and stepping back to a photo
/// just seen only render.
pub(crate) static DEV_CACHE: std::sync::Mutex<Vec<(String, shotseer::develop::Decoded)>> = std::sync::Mutex::new(Vec::new());

/// How many photos [`DEV_CACHE`] keeps (~12 MB each at 2400 px).
const DEV_CACHE_PHOTOS: usize = 3;

/// Render an edit for the live preview (decoded once per photo, ~1600 px), as a data URL.
#[tauri::command]
#[specta::specta]
pub(crate) async fn develop_preview(path: String, edit: shotseer::develop::Edit, max: u32) -> Res<String> {
    tauri::async_runtime::spawn_blocking(move || {
        let local = local_path(&path).ok_or("Not a local file.")?;
        // The decoded pixels are kept for the photo (as stored, with their orientation), so each change
        // only renders; the render itself is the library's one path (develop::render_decoded).
        // A raw is developed from its sensor data once per photo (ADR 0023), then only rendered.
        // Keyed by the profile too (ADR 0028): "Camera JPEG" starts from the camera's picture.
        let key = format!("{path}|{:?}", edit.profile);
        let src = {
            let mut c = DEV_CACHE.lock().unwrap_or_else(|p| p.into_inner());
            match c.iter().position(|(p, _)| *p == key) {
                Some(i) => {
                    let hit = c.remove(i);
                    c.push(hit);
                    c[c.len() - 1].1.clone()
                }
                None => {
                    let base = edit.base(shotseer::develop::Base::Best);
                    let d = shotseer::develop::decode_base(&local, max.clamp(400, 2400), base).ok_or("Couldn't read this photo")?;
                    if c.len() >= DEV_CACHE_PHOTOS {
                        c.remove(0);
                    }
                    c.push((key.clone(), d.clone()));
                    d
                }
            }
        };
        let out = shotseer::develop::render_decoded(&local, src, &edit);
        let buf = shotseer::preview::encode_jpeg(&out, 88).ok_or("Couldn't encode the preview")?;
        use base64::Engine as _;
        Ok(format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(buf)))
    })
    .await
    .map_err(err)?
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn get_edit(path: String) -> shotseer::develop::Edit {
    // Shotseer's edit, else Lightroom's settings read back from the sidecar (ADR 0019), saved only once the user edits.
    tauri::async_runtime::spawn_blocking(move || local_path(&path).map(|p| shotseer::develop::initial_edit(&p).0).unwrap_or_default())
        .await
        .unwrap_or_default()
}

/// Where the edit the panel shows comes from, for its "Lightroom edit (approximate)" badge.
#[derive(Debug, Clone, Serialize, specta::Type)]
pub(crate) struct EditOrigin {
    pub source: shotseer::develop::EditSource,
    /// What Lightroom set that couldn't be carried, in words (only for `lightroom`).
    pub not_carried: Vec<String>,
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn edit_origin(path: String) -> EditOrigin {
    tauri::async_runtime::spawn_blocking(move || {
        let (_, source, not_carried) = local_path(&path).map(|p| shotseer::develop::initial_edit(&p)).unwrap_or((
            Default::default(),
            shotseer::develop::EditSource::None,
            vec![],
        ));
        EditOrigin { source, not_carried }
    })
    .await
    .unwrap_or(EditOrigin { source: shotseer::develop::EditSource::None, not_carried: vec![] })
}

/// Every saved edit, whatever saved it, tells the UI its new thumbnail stamp (`edit-saved`).
pub(crate) fn watch_saved_edits(app: &AppHandle) {
    let app = app.clone();
    shotseer::develop::on_saved(move |key, stamp| {
        let _ = EditSavedEvent(key.display().to_string(), stamp.map(String::from)).emit(&app);
    });
}

/// Slow masks (the person cut-out, ADR 0033) are made in the background here; when one lands, the
/// Edit view fetches its photo's person matte again (`matte-ready`).
pub(crate) fn watch_mattes(app: &AppHandle) {
    shotseer::masks::work_in_background(true);
    // The matte and people caches forget a photo before the Edit view is told to fetch it again.
    shotseer::develop::matte::follow_landings();
    let app = app.clone();
    shotseer::masks::on_landed(move |file| {
        let _ = MatteReadyEvent(file.display().to_string()).emit(&app);
    });
}

/// Runs on the writer thread, in the order edits were made (see `serial_writes`). Returns what
/// changed, in words ("Exposure +0.70 EV"), for the undo toast.
#[tauri::command]
#[specta::specta]
pub(crate) fn save_edit(path: String, edit: shotseer::develop::Edit) -> Res<String> {
    let p = local_path(&path).ok_or("Not a local file.")?;
    shotseer::develop::save_edit(&p, &edit).map_err(err)
}

/// Several photos' edits at once (undoing a paste). Writer thread.
#[tauri::command]
#[specta::specta]
pub(crate) fn save_edits(edits: Vec<(String, shotseer::develop::Edit)>) -> Res<()> {
    for (path, e) in &edits {
        let p = local_path(path).ok_or("Not a local file.")?;
        shotseer::develop::save_edit(&p, e).map_err(err)?;
    }
    Ok(())
}

/// Paste `tools` from `from` onto each photo's saved edit. Returns each photo's edit from before,
/// for Undo. Writer thread, so it lands after any edit still being saved.
#[tauri::command]
#[specta::specta]
pub(crate) fn paste_edit(
    paths: Vec<String>,
    from: shotseer::develop::Edit,
    tools: Vec<shotseer::develop::history::Tool>,
) -> Res<Vec<(String, shotseer::develop::Edit)>> {
    let mut before = vec![];
    for path in paths {
        let p = local_path(&path).ok_or("Not a local file.")?;
        // Pasted onto what the photo shows (Shotseer's edit, else Lightroom's read-back), as the panel starts from.
        let was = shotseer::develop::effective_edit(&p);
        shotseer::develop::save_edit(&p, &shotseer::develop::history::paste(&was, &from, &tools)).map_err(err)?;
        before.push((path, was));
    }
    Ok(before)
}

/// A photo's edit history, newest last.
#[tauri::command]
#[specta::specta]
pub(crate) async fn edit_history(path: String) -> Vec<shotseer::develop::history::Step> {
    tauri::async_runtime::spawn_blocking(move || local_path(&path).map(|p| shotseer::develop::history_of(&p)).unwrap_or_default())
        .await
        .unwrap_or_default()
}

/// The rotation that levels a photo and how sure it is (`angle` null: "No horizon found").
/// Measured on the photo as shot, so the result replaces the edit's angle rather than adding to it.
#[tauri::command]
#[specta::specta]
pub(crate) async fn auto_straighten(path: String) -> shotseer::horizon::Level {
    let none = shotseer::horizon::Level { angle: None, confidence: 0.0, source: shotseer::horizon::LevelSource::None };
    tauri::async_runtime::spawn_blocking(move || local_path(&path).and_then(|p| shotseer::horizon::level_photo(&p)))
        .await
        .ok()
        .flatten()
        .unwrap_or(none)
}

/// Set by Cancel in the Export sheet; the running export stops after the current photo.
static EXPORT_CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Where a photo's export goes: the chosen folder, else `<exports>/<year>/<the library day's folder>`
/// (exports: Settings, else beside the library).
fn export_dir(p: &Path, chosen: Option<&str>, s: &Settings) -> Res<PathBuf> {
    if let Some(c) = chosen.filter(|c| !c.trim().is_empty()) {
        return local_path(c).ok_or_else(|| Problem::said("That folder isn't on this computer."));
    }
    let root = shotseer::library::root_of(p).ok_or("This photo isn't in a Shotseer library: choose a folder to export to.")?;
    let exports_root = s.exports.clone().unwrap_or_else(|| root.parent().unwrap_or(&root).join("Exports"));
    let day = p.parent().and_then(|d| d.file_name()).map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
    let year = day.get(..4).filter(|y| y.chars().all(|c| c.is_ascii_digit())).unwrap_or("Undated").to_string();
    Ok(exports_root.join(year).join(day))
}

/// One photo's export.
#[derive(Debug, Clone, Serialize, specta::Type)]
pub(crate) struct ExportResult {
    pub photo: String,
    /// The file written (or, when skipped, the one already there).
    pub out: Option<String>,
    pub skipped: bool,
    pub error: Option<String>,
    /// Exported with Lightroom's edit read back, and what of it couldn't be carried (ADR 0019).
    pub note: Option<String>,
}

/// What an export did: every photo's result, the folders written to.
#[derive(Debug, Clone, Serialize, specta::Type)]
pub(crate) struct ExportReport {
    pub results: Vec<ExportResult>,
    pub folders: Vec<String>,
    pub written: usize,
    pub skipped: usize,
    pub failed: usize,
    pub cancelled: bool,
}

/// Export photos with their edits (J5-03…J5-08): each photo's result (a failure doesn't stop the
/// rest), progress as `export-progress`, Cancel between photos (`export_cancel`). `dest` None:
/// the exports folder by year and day.
#[tauri::command]
#[specta::specta]
pub(crate) async fn export_photos(
    app: AppHandle,
    paths: Vec<String>,
    options: shotseer::develop::export::Options,
    dest: Option<String>,
) -> Res<ExportReport> {
    EXPORT_CANCEL.store(false, std::sync::atomic::Ordering::SeqCst);
    tauri::async_runtime::spawn_blocking(move || {
        let s = Settings::load();
        let mut rep = ExportReport { results: vec![], folders: vec![], written: 0, skipped: 0, failed: 0, cancelled: false };
        let _ = ExportProgressEvent(0, paths.len()).emit(&app);
        for (i, path) in paths.iter().enumerate() {
            if EXPORT_CANCEL.load(std::sync::atomic::Ordering::SeqCst) {
                rep.cancelled = true;
                break;
            }
            let mut note = None;
            let mut one = || -> Res<shotseer::develop::export::Outcome> {
                let p = local_path(path).ok_or("Not a local file.")?;
                let dir = export_dir(&p, dest.as_deref(), &s)?;
                // The effective edit: Shotseer's, else Lightroom's read back (said when approximate).
                let (edit, source, not_carried) = shotseer::develop::initial_edit(&p);
                note = shotseer::develop::approximate_note(source, &not_carried);
                let out = shotseer::develop::export::export(&p, &edit, &dir, &options, i).map_err(err)?;
                if let (shotseer::develop::export::Outcome::Written(w), Some(root)) = (&out, shotseer::library::root_of(&p)) {
                    let shoot = dir
                        .strip_prefix(dir.parent().and_then(Path::parent).unwrap_or(&dir))
                        .map(|r| r.to_string_lossy().replace('\\', "/"))
                        .unwrap_or_default();
                    let taken = shotseer::media::read_meta(&p).and_then(|m| m.taken);
                    let _ = shotseer::picks::append_record(&root, w, &p, &shoot, taken);
                }
                Ok(out)
            };
            let r = match one() {
                Ok(shotseer::develop::export::Outcome::Written(w)) => {
                    rep.written += 1;
                    ExportResult {
                        photo: path.clone(),
                        out: Some(w.display().to_string()),
                        skipped: false,
                        error: None,
                        note: note.clone(),
                    }
                }
                Ok(shotseer::develop::export::Outcome::Skipped(w)) => {
                    rep.skipped += 1;
                    ExportResult { photo: path.clone(), out: Some(w.display().to_string()), skipped: true, error: None, note: None }
                }
                Err(e) => {
                    rep.failed += 1;
                    ExportResult { photo: path.clone(), out: None, skipped: false, error: Some(e.to_string()), note: None }
                }
            };
            if let Some(dir) = r.out.as_deref().and_then(|o| Path::new(o).parent()).map(|d| d.display().to_string())
                && !rep.folders.contains(&dir)
            {
                rep.folders.push(dir);
            }
            rep.results.push(r);
            let _ = ExportProgressEvent(i + 1, paths.len()).emit(&app);
        }
        Ok(rep)
    })
    .await
    .map_err(err)?
}

/// Stop the running export after the photo it's on.
#[tauri::command]
#[specta::specta]
pub(crate) fn export_cancel() {
    EXPORT_CANCEL.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// What the Export sheet says before exporting: where the files go and, for one photo, its pixel
/// size at that size (J5-17: a RAW exports at its built-in preview's size; `small` under 3000 px).
#[derive(Debug, Clone, Serialize, specta::Type)]
pub(crate) struct ExportPlan {
    pub folder: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub raw_preview: bool,
    pub small: bool,
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn export_plan(path: String, size: shotseer::develop::export::Size, dest: Option<String>) -> ExportPlan {
    tauri::async_runtime::spawn_blocking(move || {
        let p = local_path(&path);
        let folder = p.as_deref().and_then(|p| export_dir(p, dest.as_deref(), &Settings::load()).ok()).map(|d| d.display().to_string());
        let raw_preview = p.as_deref().is_some_and(|p| shotseer::media::classify(p) == Some(shotseer::media::Kind::Raw));
        let full = p.as_deref().and_then(shotseer::develop::export::source_size);
        let wh = p.as_deref().and_then(|p| shotseer::develop::export::planned_size(p, &shotseer::develop::effective_edit(p), &size));
        ExportPlan {
            folder,
            width: wh.map(|w| w.0),
            height: wh.map(|w| w.1),
            raw_preview,
            small: raw_preview && full.is_some_and(|(w, h)| w.max(h) < 3000),
        }
    })
    .await
    .unwrap_or(ExportPlan { folder: None, width: None, height: None, raw_preview: false, small: false })
}

/// "Save frame" (J5-18): the clip's frame at `at` seconds as a JPEG beside the clip, with the clip's
/// metadata (its shot time moved on by `at`, camera, caption, keywords, place). Returns the file.
#[tauri::command]
#[specta::specta]
pub(crate) async fn save_frame(path: String, at: f64) -> Res<String> {
    tauri::async_runtime::spawn_blocking(move || {
        let p = local_path(&path).ok_or("Not a local file.")?;
        shotseer::develop::export::save_frame(&p, at).map(|f| f.display().to_string()).map_err(err)
    })
    .await
    .map_err(err)?
}

/// Choose a picture for the export watermark (PNG with transparency, or JPEG).
#[tauri::command]
#[specta::specta]
pub(crate) async fn pick_image(app: AppHandle) -> Option<String> {
    let r = app
        .dialog()
        .file()
        .set_title("Choose a watermark picture")
        .add_filter("Picture", &["png", "jpg", "jpeg", "svg"])
        .blocking_pick_file()
        .and_then(|p| p.into_path().ok())
        .map(|p| p.display().to_string());
    crate::platform::leave_cards();
    r
}

// ---------- dust (stream DUST: named hunk) ----------

/// The day's dust specks on one photo for the "Visualize spots" overlay, and its orientation
/// (the preview places the edit's sensor-coordinate spots with it).
#[tauri::command]
#[specta::specta]
pub(crate) async fn dust_photo(path: String) -> Res<shotseer::dust::fix::PhotoDust> {
    tauri::async_runtime::spawn_blocking(move || {
        let p = local_path(&path).ok_or("Not a local file.")?;
        shotseer::dust::fix::photo_view(&p, None).map_err(err)
    })
    .await
    .map_err(err)?
}

/// "Remove dust" on one photo: measure the day's specks in it and save them in its edit
/// (spots placed by hand stay). Returns the edit as saved.
#[tauri::command]
#[specta::specta]
pub(crate) async fn remove_dust(path: String) -> Res<shotseer::develop::Edit> {
    tauri::async_runtime::spawn_blocking(move || {
        let p = local_path(&path).ok_or("Not a local file.")?;
        shotseer::dust::fix::remove_photo(&p, None).map_err(err)?;
        Ok(shotseer::develop::edit_for(&p))
    })
    .await
    .map_err(err)?
}

/// The Spot tool (J5-11): a spot placed, moved or resized by hand, with its source: `source` is
/// where the user dragged it (offset from the centre, fractions of the long edge), else a source
/// dragged before stays and an automatic one is chosen again from nearby clean texture. `others`:
/// the edit's other spots, which the source keeps clear of. Not saved: the panel saves the edit,
/// so each action is one undo step.
#[tauri::command]
#[specta::specta]
pub(crate) async fn place_spot(
    path: String,
    spot: shotseer::dust::Spot,
    others: Vec<shotseer::dust::Spot>,
    source: Option<[f32; 2]>,
) -> Res<shotseer::dust::Spot> {
    tauri::async_runtime::spawn_blocking(move || {
        let p = local_path(&path).ok_or("Not a local file.")?;
        shotseer::dust::hand::place(&p, &spot, &others, source).map_err(err)
    })
    .await
    .map_err(err)?
}

/// "Remove dust" on every photo of a day folder; `dust-progress` (done, total) as it goes.
#[tauri::command]
#[specta::specta]
pub(crate) async fn remove_dust_day(app: AppHandle, day: String) -> Res<Vec<shotseer::dust::fix::Removed>> {
    tauri::async_runtime::spawn_blocking(move || {
        let d = local_path(&day).ok_or("Not a local folder.")?;
        shotseer::dust::fix::remove_day(&d, None, &|done, total| {
            let _ = DustProgressEvent(done, total).emit(&app);
        })
        .map_err(err)
    })
    .await
    .map_err(err)?
}

/// The day's dust for the Dust filter: photos showing specks (analysed once, then cached).
#[tauri::command]
#[specta::specta]
pub(crate) async fn dust_day(day: String) -> Res<shotseer::dust::fix::DaySummary> {
    tauri::async_runtime::spawn_blocking(move || {
        let d = local_path(&day).ok_or("Not a local folder.")?;
        shotseer::dust::fix::day_summary(&d, None).map_err(err)
    })
    .await
    .map_err(err)?
}

/// Every camera body's dust across the library's analysed days (appearing / gone specks).
#[tauri::command]
#[specta::specta]
pub(crate) async fn dust_body_maps(library: String) -> Res<Vec<shotseer::dust::body::BodyMap>> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = local_path(&library).ok_or("Not a local folder.")?;
        Ok(shotseer::dust::body::build(&shotseer::dust::body::cached_days(&root.join(shotseer::library::STATE_DIR))))
    })
    .await
    .map_err(err)?
}

// ---------- suggested edits and marked subjects (stream AIEDIT, ADR 0019 addendum) ----------

/// A photo's suggested edit for the loupe: the suggestion (reason, stale) and the edit it would
/// make (the effective edit with its look), for before/after. None: no suggestion.
#[derive(Debug, Clone, Serialize, specta::Type)]
pub(crate) struct SuggestionView {
    pub status: shotseer::develop::suggest::SuggestionStatus,
    pub edit: shotseer::develop::Edit,
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn get_suggestion(path: String) -> Option<SuggestionView> {
    tauri::async_runtime::spawn_blocking(move || {
        let p = local_path(&path)?;
        let status = shotseer::develop::suggest::get(&p)?;
        let edit = status.suggestion.look.onto(&shotseer::develop::effective_edit(&p));
        Some(SuggestionView { status, edit })
    })
    .await
    .ok()
    .flatten()
}

/// Apply a photo's suggestion: one saved change (the owner's crop kept), the suggestion gone.
/// Returns what Undo needs (the edit before, the suggestion). Writer thread.
#[tauri::command]
#[specta::specta]
pub(crate) fn apply_suggestion(path: String) -> Res<shotseer::develop::suggest::Applied> {
    let p = local_path(&path).ok_or("Not a local file.")?;
    shotseer::develop::suggest::apply(&shotseer::develop::edit_key(&p)).map_err(err)
}

/// "Apply all suggestions" for a day folder: each ready one applied (stale ones left, counted).
/// Writer thread.
#[tauri::command]
#[specta::specta]
pub(crate) fn apply_suggestions_day(day: String) -> Res<(Vec<shotseer::develop::suggest::Applied>, usize)> {
    let d = local_path(&day).ok_or("Not a local folder.")?;
    let mut done = vec![];
    let mut stale = 0;
    for (file, st) in shotseer::develop::suggest::in_folder(&d) {
        if st.stale {
            stale += 1;
            continue;
        }
        done.push(shotseer::develop::suggest::apply(&file).map_err(err)?);
    }
    Ok((done, stale))
}

/// Forget a photo's suggestion; returns it (for Undo). Writer thread.
#[tauri::command]
#[specta::specta]
pub(crate) fn dismiss_suggestion(path: String) -> Res<Option<shotseer::develop::suggest::Suggestion>> {
    let p = local_path(&path).ok_or("Not a local file.")?;
    shotseer::develop::suggest::dismiss(&shotseer::develop::edit_key(&p)).map_err(err)
}

/// Put a suggestion back (undoing an apply or a dismiss). Writer thread.
#[tauri::command]
#[specta::specta]
pub(crate) fn restore_suggestion(path: String, suggestion: shotseer::develop::suggest::Suggestion) -> Res<()> {
    let p = local_path(&path).ok_or("Not a local file.")?;
    shotseer::develop::suggest::restore(&shotseer::develop::edit_key(&p), &suggestion).map_err(err)
}

/// The subjects marked by hand on a photo, in its cropped output now.
#[tauri::command]
#[specta::specta]
pub(crate) async fn get_subjects(path: String) -> Vec<shotseer::develop::subjects::Subject> {
    tauri::async_runtime::spawn_blocking(move || local_path(&path).map(|p| shotseer::develop::subjects::get(&p)).unwrap_or_default())
        .await
        .unwrap_or_default()
}

/// Mark a photo's subjects (in its cropped output now; empty clears). `aspect`: the upright photo's
/// width / height when the loupe knows it. Returns them as kept. Writer thread.
#[tauri::command]
#[specta::specta]
pub(crate) fn set_subjects(
    path: String,
    subjects: Vec<shotseer::develop::subjects::Subject>,
    aspect: Option<f32>,
) -> Res<Vec<shotseer::develop::subjects::Subject>> {
    let p = local_path(&path).ok_or("Not a local file.")?;
    shotseer::develop::subjects::set(&p, &subjects, aspect).map_err(err)
}
