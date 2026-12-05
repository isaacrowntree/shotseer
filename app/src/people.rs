//! People in the app (ADR 0018): the opt-in, finding people in the background, the People view's
//! persons and corrections, and the person filter of the day, month and search views.

use crate::prelude::*;

/// This module's commands, joined with every other module's by `every_command!` in main.rs.
macro_rules! people_commands {
    ($next:ident $end:ident [$($done:tt)*] $($rest:tt)*) => {
        $next!($end [$($done)*
            people::people_status,
            people::people_setup,
            people::people_list,
            people::person_faces,
            people::people_photos,
            people::people_shots,
            people::person_rename,
            people::person_hide,
            people::person_cover,
            people::people_merge,
            people::people_split,
            people::person_not,
            people::person_forget,
            people::people_forget_all,
        ] $($rest)*)
    };
}
pub(crate) use people_commands;
use shotseer::people::{self, Model, Store};

/// What the UI needs to show People's state.
#[derive(Serialize, specta::Type)]
pub(crate) struct PeopleStatus {
    /// Switched on in Settings.
    pub enabled: bool,
    /// The commercial-use question was answered (None: not asked yet).
    pub commercial: Option<bool>,
    /// The model the answer asks for, and the one that actually runs (None: People can't run).
    pub wanted: Model,
    pub running: Option<Model>,
    /// Why People isn't running, or why it runs another model than asked for: a plain sentence.
    pub note: Option<String>,
    /// The InsightFace licence summary shown before the user answers No, and its version.
    pub terms: String,
    pub terms_version: String,
    pub persons: u32,
    pub faces: u32,
}

/// One person card: the person and their cover face as a data URL.
#[derive(Serialize, specta::Type)]
pub(crate) struct PersonCard {
    pub person: people::Person,
    pub image: Option<String>,
}

/// One face of a person (for corrections).
#[derive(Serialize, specta::Type)]
pub(crate) struct FaceCard {
    pub id: i64,
    /// The photo it's in (absolute path).
    pub photo: String,
    pub image: String,
}

fn library() -> Res<PathBuf> {
    photo_library().ok_or_else(|| Problem::said("Set a photo library first."))
}

fn store() -> Res<Store> {
    Store::open(&library()?).map_err(err)
}

fn data_url(jpeg: &[u8]) -> String {
    use base64::Engine as _;
    format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(jpeg))
}

fn status_now() -> PeopleStatus {
    let s = Settings::load().people;
    let (running, note) = if !s.enabled {
        (None, None)
    } else {
        match people::load(&s) {
            // Recognising needs faces found first: without a face engine nothing new is looked at.
            Ok((r, note)) => match shotseer::faces::Engine::why_off() {
                Some(why) => (None, Some(format!("People needs face detection. {why}"))),
                None => (Some(r.model), note),
            },
            Err(why) => (None, Some(why)),
        }
    };
    let (persons, faces) = photo_library()
        .filter(|l| Store::path(l).exists())
        .and_then(|l| Store::open(&l).ok())
        .map(|st| (st.counts().map(|c| c.len()).unwrap_or(0) as u32, st.faces().map(|f| f.len()).unwrap_or(0) as u32))
        .unwrap_or((0, 0));
    PeopleStatus {
        enabled: s.enabled,
        commercial: s.commercial,
        wanted: people::model::wanted(&s),
        running,
        note,
        terms: shotseer::components::ARCFACE_TERMS.into(),
        terms_version: shotseer::components::ARCFACE_TERMS_VERSION.into(),
        persons,
        faces,
    }
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn people_status() -> Res<PeopleStatus> {
    tauri::async_runtime::spawn_blocking(status_now).await.map_err(err)
}

/// Switch People on or off, with the answer to "Do you use shotseer for paid or commercial
/// work?" (No also records that the InsightFace terms summary was shown and accepted).
#[tauri::command]
#[specta::specta]
pub(crate) async fn people_setup(app: AppHandle, enabled: bool, commercial: bool) -> Res<PeopleStatus> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut s = Settings::load();
        s.people.enabled = enabled;
        if enabled {
            s.people.commercial = Some(commercial);
            s.people.arcface_terms = (!commercial)
                .then(|| format!("{} @ {}", shotseer::components::ARCFACE_TERMS_VERSION, chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ")));
        }
        s.save().map_err(err)?;
        if enabled {
            spawn_people(app);
        }
        Ok(status_now())
    })
    .await
    .map_err(err)?
}

/// Every person with faces (hidden ones too, flagged), most photographed first.
#[tauri::command]
#[specta::specta]
pub(crate) async fn people_list() -> Res<Vec<PersonCard>> {
    tauri::async_runtime::spawn_blocking(|| {
        let st = store()?;
        let all = people::persons(&st).map_err(err)?;
        Ok(all.into_iter().map(|p| PersonCard { image: p.cover.and_then(|c| st.crop(c)).map(|j| data_url(&j)), person: p }).collect())
    })
    .await
    .map_err(err)?
}

/// A person's faces, best first (for picking a cover and correcting).
#[tauri::command]
#[specta::specta]
pub(crate) async fn person_faces(person: i64) -> Res<Vec<FaceCard>> {
    tauri::async_runtime::spawn_blocking(move || {
        let lib = library()?;
        let st = Store::open(&lib).map_err(err)?;
        let mut faces: Vec<_> = st.faces().map_err(err)?.into_iter().filter(|f| f.person == Some(person)).collect();
        faces.sort_by(|a, b| b.quality().total_cmp(&a.quality()).then(a.id.cmp(&b.id)));
        Ok(faces
            .into_iter()
            .filter_map(|f| Some(FaceCard { id: f.id, photo: st.abs(&f.rel).display().to_string(), image: data_url(&st.crop(f.id)?) }))
            .collect())
    })
    .await
    .map_err(err)?
}

/// Photos (absolute paths) with all of these persons in them: the person filter.
#[tauri::command]
#[specta::specta]
pub(crate) async fn people_photos(persons: Vec<i64>) -> Res<Vec<String>> {
    tauri::async_runtime::spawn_blocking(move || {
        let lib = library()?;
        Ok(people::photos_with(&lib, &persons).map_err(err)?.into_iter().map(|p| p.display().to_string()).collect())
    })
    .await
    .map_err(err)?
}

/// The shots of these persons (all of them in each), newest first, for the People view.
#[tauri::command]
#[specta::specta]
pub(crate) async fn people_shots(persons: Vec<i64>) -> Res<Vec<Shot>> {
    tauri::async_runtime::spawn_blocking(move || {
        let lib = library()?;
        let paths = people::photos_with(&lib, &persons).map_err(err)?;
        let items: Vec<Item> = paths.iter().filter_map(|p| Item::from_path(p)).collect();
        let mut shots: Vec<Shot> = items.iter().map(|i| make_shot(&i.group, &[i])).collect();
        shots.sort_by(|a, b| b.taken.cmp(&a.taken));
        Ok(shots)
    })
    .await
    .map_err(err)?
}

/// A change to persons, then what the XMP keywords need (names written as `People|Name` when
/// that's switched on).
fn changed(app: &AppHandle, photos: Vec<String>) {
    let _ = PeopleChangedEvent(()).emit(app);
    if Settings::load().people.xmp_names && !photos.is_empty() {
        std::thread::spawn(move || {
            for p in photos {
                shotseer::xmp::after_change(Path::new(&p), shotseer::xmp::Force::default());
            }
        });
    }
}

fn photos_of(st: &Store, persons: &[i64]) -> Vec<String> {
    persons.iter().flat_map(|&p| st.photos_of(p).unwrap_or_default()).map(|r| st.abs(&r).display().to_string()).collect()
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn person_rename(app: AppHandle, person: i64, name: Option<String>) -> Res<()> {
    tauri::async_runtime::spawn_blocking(move || {
        let st = store()?;
        st.rename(person, name.as_deref()).map_err(err)?;
        changed(&app, photos_of(&st, &[person]));
        Ok(())
    })
    .await
    .map_err(err)?
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn person_hide(app: AppHandle, person: i64, hidden: bool) -> Res<()> {
    tauri::async_runtime::spawn_blocking(move || {
        let st = store()?;
        st.set_hidden(person, hidden).map_err(err)?;
        changed(&app, photos_of(&st, &[person]));
        Ok(())
    })
    .await
    .map_err(err)?
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn person_cover(app: AppHandle, person: i64, face: i64) -> Res<()> {
    tauri::async_runtime::spawn_blocking(move || {
        store()?.set_cover(person, face).map_err(err)?;
        changed(&app, vec![]);
        Ok(())
    })
    .await
    .map_err(err)?
}

/// Merge persons into the first.
#[tauri::command]
#[specta::specta]
pub(crate) async fn people_merge(app: AppHandle, persons: Vec<i64>) -> Res<()> {
    tauri::async_runtime::spawn_blocking(move || {
        let (&into, from) = persons.split_first().ok_or("Pick the people to merge")?;
        let st = store()?;
        st.merge(into, from).map_err(err)?;
        changed(&app, photos_of(&st, &[into]));
        Ok(())
    })
    .await
    .map_err(err)?
}

/// Move faces to a new person of their own; returns its id.
#[tauri::command]
#[specta::specta]
pub(crate) async fn people_split(app: AppHandle, faces: Vec<i64>) -> Res<i64> {
    tauri::async_runtime::spawn_blocking(move || {
        let st = store()?;
        let id = st.split(&faces).map_err(err)?;
        changed(&app, photos_of(&st, &[id]));
        Ok(id)
    })
    .await
    .map_err(err)?
}

/// "Not this person".
#[tauri::command]
#[specta::specta]
pub(crate) async fn person_not(app: AppHandle, person: i64, faces: Vec<i64>) -> Res<()> {
    tauri::async_runtime::spawn_blocking(move || {
        let st = store()?;
        let photos: Vec<String> =
            faces.iter().filter_map(|&f| st.face(f).ok().flatten()).map(|f| st.abs(&f.rel).display().to_string()).collect();
        st.not_person(person, &faces).map_err(err)?;
        st.drop_empty().map_err(err)?;
        changed(&app, photos);
        Ok(())
    })
    .await
    .map_err(err)?
}

/// Forget one person: name, grouping and their faces.
#[tauri::command]
#[specta::specta]
pub(crate) async fn person_forget(app: AppHandle, person: i64) -> Res<()> {
    tauri::async_runtime::spawn_blocking(move || {
        let st = store()?;
        let photos = photos_of(&st, &[person]);
        st.forget_person(person).map_err(err)?;
        changed(&app, photos);
        Ok(())
    })
    .await
    .map_err(err)?
}

/// "Forget all faces": every face, vector, crop, person and name of the library is deleted, and
/// People is switched off. Photos are untouched.
#[tauri::command]
#[specta::specta]
pub(crate) async fn people_forget_all(app: AppHandle) -> Res<PeopleStatus> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut s = Settings::load();
        s.people.enabled = false;
        s.save().map_err(err)?;
        // Wait for a running index to stop (it checks `enabled` every 16 photos).
        while PEOPLE_INDEXING.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(50));
        }
        let lib = library()?;
        let names = Store::open(&lib).ok().map(|st| photos_of(&st, &st.counts().unwrap_or_default().into_keys().collect::<Vec<_>>()));
        people::store::forget_all(&lib).map_err(err)?;
        changed(&app, names.unwrap_or_default());
        Ok(status_now())
    })
    .await
    .map_err(err)?
}

pub(crate) static PEOPLE_INDEXING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static PEOPLE_AGAIN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Find people in new photos in the background (after imports, at startup, when switched on).
pub(crate) fn spawn_people(app: AppHandle) {
    if !Settings::load().people.enabled {
        return;
    }
    if PEOPLE_INDEXING.swap(true, Ordering::SeqCst) {
        PEOPLE_AGAIN.store(true, Ordering::SeqCst);
        return;
    }
    std::thread::spawn(move || {
        loop {
            PEOPLE_AGAIN.store(false, Ordering::SeqCst);
            let s = Settings::load().people;
            let Some(lib) = photo_library().filter(|_| s.enabled) else { break };
            let r = people::index_library(&lib, &s, None, |d, total| {
                let _ = PeopleProgressEvent(d, total).emit(&app);
                // Switched off (or "Forget all faces") meanwhile: stop at the next photo.
                d % 16 != 0 || Settings::load().people.enabled
            });
            if let Err(e) = &r {
                tracing::warn!("shotseer: people: {e:#}");
            }
            let _ = PeopleProgressEvent(0usize, 0usize).emit(&app);
            let _ = PeopleChangedEvent(()).emit(&app);
            if !PEOPLE_AGAIN.load(Ordering::SeqCst) {
                break;
            }
        }
        PEOPLE_INDEXING.store(false, Ordering::SeqCst);
    });
}
