//! Looks (stream UICLUB, ADR 0028): Edit's Looks panel and "Apply a look" for a selection. The work
//! is `siftshot::develop::looks` (shared with `siftshot looks`); here: thumbnails of each look on the
//! photo, a look made in full for the loupe (the panel applies it as an edit, one undo step), the
//! Amount, your looks, and a selection done in the background, one photo at a time, with progress
//! and the photos whose check needs a look.

use crate::prelude::*;
use siftshot::develop::looks::{self, LookInfo, LookMade, Mode, SavedLook};
use siftshot::develop::{Edit, history::Tool};

macro_rules! looks_commands {
    ($next:ident $end:ident [$($done:tt)*] $($rest:tt)*) => {
        $next!($end [$($done)*
            looks::looks_list,
            looks::look_previews,
            looks::look_make,
            looks::look_amount,
            looks::looks_save,
            looks::looks_rename,
            looks::looks_delete,
            looks::looks_restore,
            looks::looks_favourite,
            looks::looks_apply,
            looks::looks_cancel,
        ] $($rest)*)
    };
}
pub(crate) use looks_commands;

/// Every look: built-in, then yours (favourites first).
#[tauri::command]
#[specta::specta]
pub(crate) async fn looks_list() -> Vec<LookInfo> {
    tauri::async_runtime::spawn_blocking(looks::list).await.unwrap_or_default()
}

/// A look on a photo for the panel: its edit at 100% made in full (who the lift follows, keep-outs
/// found and fixed, the checks), so the thumbnail and the hover preview are what a click applies,
/// and a small thumbnail of it.
#[derive(Debug, Clone, Serialize, specta::Type)]
pub(crate) struct LookPreview {
    pub id: String,
    pub edit: Edit,
    /// A JPEG data URL, ~160 px.
    pub thumb: String,
}

/// A preview's key: the photo, its edit stamp, the look.
type PreviewKey = (String, String, String);

/// The previews made so far, with the look made in full each came from (a click applies that one).
static PREVIEWS: Mutex<Vec<(PreviewKey, LookPreview, LookMade)>> = Mutex::new(Vec::new());
const PREVIEWS_KEPT: usize = 48;

fn stamp_of(p: &Path) -> String {
    siftshot::develop::effective_stamp_of(p).unwrap_or_default()
}

/// Each look's preview on a photo (cached per photo, its edit and the look).
#[tauri::command]
#[specta::specta]
pub(crate) async fn look_previews(path: String) -> Res<Vec<LookPreview>> {
    tauri::async_runtime::spawn_blocking(move || {
        let p = siftshot::develop::edit_key(&local_path(&path).ok_or("Not a local file.")?);
        let stamp = stamp_of(&p);
        let engine = siftshot::faces::Engine::load();
        let mut out = vec![];
        let mut small: Option<siftshot::develop::Decoded> = None;
        for l in looks::list() {
            let key = (path.clone(), stamp.clone(), l.id.clone());
            if let Some(hit) =
                PREVIEWS.lock().unwrap_or_else(|p| p.into_inner()).iter().find(|(k, ..)| *k == key).map(|(_, v, _)| v.clone())
            {
                out.push(hit);
                continue;
            }
            // In full: a quick look has no people to lift and draws the mask's ellipses instead.
            let Ok(m) = looks::make(&p, &l.id, Mode::Full, engine.as_ref()) else { continue };
            let base = m.edit.profile.base(siftshot::develop::Base::Camera);
            let d = match &small {
                Some(d) if base == siftshot::develop::Base::Camera => d.clone(),
                _ => {
                    let d = siftshot::develop::decode_base(&p, 320, base).ok_or("Couldn't read this photo")?;
                    if base == siftshot::develop::Base::Camera {
                        small = Some(d.clone());
                    }
                    d
                }
            };
            let img = siftshot::develop::render_decoded(&p, d, &m.edit);
            let (w, h) = img.dimensions();
            let s = 160.0 / w.max(h).max(1) as f32;
            let img = if s < 1.0 {
                image::imageops::resize(
                    &img,
                    (w as f32 * s).round() as u32,
                    (h as f32 * s).round() as u32,
                    image::imageops::FilterType::Triangle,
                )
            } else {
                img
            };
            use base64::Engine as _;
            let thumb = siftshot::preview::encode_jpeg(&img, 82)
                .map(|b| format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(b)))
                .unwrap_or_default();
            let pv = LookPreview { id: l.id.clone(), edit: m.edit.clone(), thumb };
            let mut c = PREVIEWS.lock().unwrap_or_else(|p| p.into_inner());
            if c.len() >= PREVIEWS_KEPT {
                c.remove(0);
            }
            c.push((key, pv.clone(), m));
            out.push(pv);
        }
        Ok(out)
    })
    .await
    .map_err(err)?
}

/// A look made in full on one photo (who the lift follows, keep-outs found and fixed, the keep-out
/// and lift checks): the panel applies `edit` (or its Amount) as one edit of the photo.
#[tauri::command]
#[specta::specta]
pub(crate) async fn look_make(path: String, look: String) -> Res<LookMade> {
    tauri::async_runtime::spawn_blocking(move || {
        let p = local_path(&path).ok_or("Not a local file.")?;
        // The one its thumbnail showed, when the photo's edit hasn't changed since.
        let key = (path.clone(), stamp_of(&siftshot::develop::edit_key(&p)), look.clone());
        if let Some(m) = PREVIEWS.lock().unwrap_or_else(|p| p.into_inner()).iter().find(|(k, ..)| *k == key).map(|(.., m)| m.clone()) {
            return Ok(m);
        }
        let engine = siftshot::faces::Engine::load();
        looks::make(&p, &look, Mode::Full, engine.as_ref()).map_err(err)
    })
    .await
    .map_err(err)?
}

/// `made` at `amount` percent of its change from `before` (the Amount slider; no disk).
#[tauri::command]
#[specta::specta]
pub(crate) fn look_amount(before: Edit, made: Edit, amount: f32) -> Edit {
    looks::amount(&before, &made, amount)
}

/// Save `edit` (the photo's, as the panel holds it) as a look of yours carrying `tools`.
#[tauri::command]
#[specta::specta]
pub(crate) fn looks_save(name: String, edit: Edit, tools: Vec<Tool>) -> Res<LookInfo> {
    looks::save(&name, &edit, &tools).map_err(err)
}

#[tauri::command]
#[specta::specta]
pub(crate) fn looks_rename(name: String, to: String) -> Res<LookInfo> {
    looks::rename(&name, &to).map_err(err)
}

/// Delete a look of yours; returns it for Undo.
#[tauri::command]
#[specta::specta]
pub(crate) fn looks_delete(name: String) -> Res<SavedLook> {
    looks::delete(&name).map_err(err)
}

#[tauri::command]
#[specta::specta]
pub(crate) fn looks_restore(look: SavedLook) -> Res<()> {
    looks::restore(&look).map_err(err)
}

#[tauri::command]
#[specta::specta]
pub(crate) fn looks_favourite(name: String, on: bool) -> Res<LookInfo> {
    looks::favourite(&name, on).map_err(err)
}

// ---------- a selection, in the background ----------

/// One photo of a selection done.
#[derive(Debug, Clone, Serialize, specta::Type)]
pub(crate) struct LookResult {
    pub file: String,
    /// Applied (else `why` says what went wrong).
    pub ok: bool,
    /// The check isn't ok (why says what to look at), or the look couldn't be made.
    pub why: Option<String>,
    /// For Undo: the edit before and after (null when not applied).
    pub before: Option<Edit>,
    pub after: Option<Edit>,
}

/// How far "Apply a look" to a selection is.
#[derive(Debug, Clone, Serialize, specta::Type)]
pub(crate) struct LooksProgress {
    pub look: String,
    pub done: u32,
    pub total: u32,
    /// The photo being made now.
    pub current: Option<String>,
    /// The photo just finished.
    pub result: Option<LookResult>,
    /// The run ended (finished or cancelled).
    pub finished: bool,
    pub cancelled: bool,
}

static RUNNING: Mutex<Option<Arc<std::sync::atomic::AtomicBool>>> = Mutex::new(None);

/// Apply look `look` at `amount` percent to `paths`, one photo at a time in the background (the
/// edits and caches are written per photo; never in parallel): `looks-progress` after each, the
/// last with `finished`. Errors when a run is going.
#[tauri::command]
#[specta::specta]
pub(crate) fn looks_apply(app: AppHandle, paths: Vec<String>, look: String, amount: f32) -> Res<()> {
    let info = looks::find(&look).ok_or("That look is gone.")?;
    let stop = {
        let mut r = RUNNING.lock().unwrap_or_else(|p| p.into_inner());
        if r.is_some() {
            return Err("A look is already being applied.".into());
        }
        let s = Arc::new(std::sync::atomic::AtomicBool::new(false));
        *r = Some(s.clone());
        s
    };
    std::thread::Builder::new()
        .name("looks".into())
        .spawn(move || {
            let engine = siftshot::faces::Engine::load();
            let total = paths.len() as u32;
            let send = |done: u32, current: Option<String>, result: Option<LookResult>, finished: bool, cancelled: bool| {
                let _ = LooksProgressEvent(LooksProgress { look: info.name.clone(), done, total, current, result, finished, cancelled })
                    .emit(&app);
            };
            let mut cancelled = false;
            for (i, path) in paths.iter().enumerate() {
                if stop.load(Ordering::Relaxed) {
                    cancelled = true;
                    break;
                }
                send(i as u32, Some(path.clone()), None, false, false);
                let r = match local_path(path) {
                    None => LookResult { file: path.clone(), ok: false, why: Some("not a local file".into()), before: None, after: None },
                    Some(p) => match looks::apply(&p, &info.id, amount, engine.as_ref()) {
                        Ok(a) => LookResult {
                            file: path.clone(),
                            ok: true,
                            why: a.check.filter(|c| !c.ok).and_then(|c| c.why),
                            before: Some(a.before),
                            after: Some(a.after),
                        },
                        Err(e) => LookResult { file: path.clone(), ok: false, why: Some(format!("{e:#}")), before: None, after: None },
                    },
                };
                send(i as u32 + 1, None, Some(r), false, false);
            }
            *RUNNING.lock().unwrap_or_else(|p| p.into_inner()) = None;
            send(total, None, None, true, cancelled);
        })
        .map_err(err)?;
    Ok(())
}

/// Stop "Apply a look" after the photo it is on (what's done stays, and Undo takes it back).
#[tauri::command]
#[specta::specta]
pub(crate) fn looks_cancel() {
    if let Some(s) = RUNNING.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
        s.store(true, Ordering::Relaxed);
    }
}
