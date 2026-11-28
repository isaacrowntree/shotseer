//! People across the store and the clustering (no model needed: vectors are made up).

use super::*;

fn unit(v: &[f32]) -> Vec<f32> {
    let l = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    v.iter().map(|x| x / l).collect()
}

/// A vector near axis `a` of an 8-d space, nudged by `k`.
fn near(a: usize, k: usize) -> Vec<f32> {
    let mut v = vec![0f32; 8];
    v[a] = 1.0;
    v[(a + 1 + k % 5) % 8] = 0.15 + 0.02 * (k % 3) as f32;
    unit(&v)
}

fn new_face(x: f32, vec: Vec<f32>) -> store::NewFace {
    store::NewFace { rect: [x, 0.1, 0.1, 0.1], eye_px: 30.0 + x, score: 0.9, crop: vec![], vec }
}

/// Photos of two people and a stranger: grouped into two persons; a new photo joins its person.
#[test]
fn faces_group_into_persons_and_new_photos_join_them() {
    let d = tempfile::tempdir().unwrap();
    let s = Store::open(d.path()).unwrap();
    for k in 0..6 {
        let p = store::tests_photo(d.path(), &format!("day/{k}.jpg"));
        s.put_photo(&p, "test", "m1", vec![new_face(0.1, near(0, k)), new_face(0.5, near(3, k))]).unwrap();
    }
    let p = store::tests_photo(d.path(), "day/stranger.jpg");
    s.put_photo(&p, "test", "m1", vec![new_face(0.1, near(6, 0))]).unwrap();
    group_new(&s, 0.7).unwrap();
    let people = persons(&s).unwrap();
    assert_eq!(people.len(), 2, "{people:?}");
    assert!(people.iter().all(|p| p.photos == 6));
    let maria = s.faces().unwrap().iter().find(|f| f.rel == "day/0.jpg" && f.rect[0] < 0.3).unwrap().person.unwrap();
    s.rename(maria, Some("Maria")).unwrap();
    assert_eq!(find_person(&s, "maria").unwrap(), maria);
    let p = store::tests_photo(d.path(), "day2/new.jpg");
    s.put_photo(&p, "test", "m1", vec![new_face(0.2, near(0, 9))]).unwrap();
    group_new(&s, 0.7).unwrap();
    assert_eq!(s.photos_of(maria).unwrap().len(), 7);
    let both = photos_with(d.path(), &[maria, people.iter().map(|p| p.id).find(|&i| i != maria).unwrap()]).unwrap();
    assert_eq!(both.len(), 6, "photos with both of them");
    assert_eq!(names_in(&s, &d.path().join("day/0.jpg")).unwrap(), vec!["Maria".to_string()]);
    s.set_hidden(maria, true).unwrap();
    assert!(names_in(&s, &d.path().join("day/0.jpg")).unwrap().is_empty(), "hidden persons aren't written anywhere");
}

/// Switching models: vectors are replaced (another space entirely), faces are grouped again,
/// and the names carry over to the groups that still match. A face the user moved stays put.
#[test]
fn a_model_switch_regroups_and_keeps_names() {
    let d = tempfile::tempdir().unwrap();
    let s = Store::open(d.path()).unwrap();
    let mut ids = vec![];
    for k in 0..5 {
        let p = store::tests_photo(d.path(), &format!("day/{k}.jpg"));
        ids.extend(s.put_photo(&p, "test", "old", vec![new_face(0.1, near(0, k)), new_face(0.5, near(4, k))]).unwrap());
    }
    group_new(&s, 0.7).unwrap();
    let a = s.face(ids[0]).unwrap().unwrap().person.unwrap();
    let b = s.face(ids[1]).unwrap().unwrap().person.unwrap();
    s.set_persons(&[]).unwrap();
    // Maria is named (her faces are pinned); Juan isn't, but his group must keep its id too.
    s.rename(a, Some("Maria")).unwrap();
    s.set_hidden(b, true).unwrap();
    // Unpin Maria's faces but one, so regrouping really has to find her again.
    s.conn.execute("UPDATE faces SET pinned = 0 WHERE person = ?1 AND id != ?2", [a, ids[0]]).unwrap();
    // The new model puts the same people on other axes.
    let new: Vec<(i64, Vec<f32>)> =
        ids.iter().enumerate().map(|(k, &id)| (id, if k % 2 == 0 { near(2, k / 2) } else { near(6, k / 2) })).collect();
    s.set_vecs("new", &new).unwrap();
    assert!(s.stale("new").unwrap().is_empty());
    regroup(&s, 0.7).unwrap();
    for (k, id) in ids.iter().enumerate() {
        let f = s.face(*id).unwrap().unwrap();
        assert_eq!(f.person, Some(if k % 2 == 0 { a } else { b }), "face {k}");
    }
    assert_eq!(s.person(a).unwrap().unwrap().name.as_deref(), Some("Maria"));
    assert!(s.person(b).unwrap().unwrap().hidden, "hidden stays hidden");
}

/// "Not this person" keeps a face out of that person even when it looks alike.
#[test]
fn not_this_person_sticks_through_regrouping() {
    let d = tempfile::tempdir().unwrap();
    let s = Store::open(d.path()).unwrap();
    let mut ids = vec![];
    for k in 0..4 {
        let p = store::tests_photo(d.path(), &format!("day/{k}.jpg"));
        ids.extend(s.put_photo(&p, "test", "m", vec![new_face(0.1, near(0, k))]).unwrap());
    }
    group_new(&s, 0.7).unwrap();
    let a = s.face(ids[0]).unwrap().unwrap().person.unwrap();
    s.rename(a, Some("Ana")).unwrap();
    s.not_person(a, &[ids[3]]).unwrap();
    group_new(&s, 0.7).unwrap();
    assert_eq!(s.face(ids[3]).unwrap().unwrap().person, None);
    regroup(&s, 0.7).unwrap();
    assert_ne!(s.face(ids[3]).unwrap().unwrap().person, Some(a));
}

/// A made-up identity model (a strided conv and a projection) with a given seed: deterministic,
/// so the same face always gets the same vector, and another seed is "another model".
#[cfg(target_os = "macos")]
fn toy_model(seed: u32, dim: usize) -> super::onnxpb::Graph {
    use super::onnxpb::tests::{int, ints, model, node};
    let vals =
        |n: usize, s: u32| (0..n).map(|k| (((k as u32).wrapping_mul(2654435761) ^ s) % 1000) as f32 / 500.0 - 1.0).collect::<Vec<f32>>();
    let m = model(
        &[
            ("w", vec![4, 3, 16, 16], vals(4 * 3 * 256, seed)),
            ("b", vec![4], vals(4, seed + 1)),
            ("g", vec![dim as i64, 4 * 7 * 7], vals(dim * 196, seed + 2)),
            ("gb", vec![dim as i64], vals(dim, seed + 3)),
        ],
        &[
            node("Conv", &["data", "w", "b"], "c", &[ints("strides", &[16, 16])]),
            node("Relu", &["c"], "r", &[]),
            node("Flatten", &["r"], "f", &[]),
            node("Gemm", &["f", "g", "gb"], "out", &[int("transB", 1)]),
        ],
        "data",
        "out",
    );
    super::onnxpb::parse(&m).unwrap()
}

/// The whole run on a throwaway library with real faces (a public-domain portrait, twice, and a
/// picture without anyone): faces found with Apple Vision, aligned, embedded, stored and grouped
/// into one person; a second run has nothing to do; switching models re-embeds the stored crops
/// without reading a photo again and the person keeps their name. Photos are never written.
#[cfg(target_os = "macos")]
#[test]
fn index_a_library_then_switch_models() {
    let d = tempfile::tempdir().unwrap();
    let lib = d.path();
    let day = lib.join("2026/2026-11-27");
    std::fs::create_dir_all(&day).unwrap();
    let portrait = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/faces/armstrong.jpg");
    for n in ["DSC0001.JPG", "DSC0002.JPG"] {
        std::fs::copy(&portrait, day.join(n)).unwrap();
    }
    crate::testkit::picture(3, 800, 600).save(day.join("DSC0003.JPG")).unwrap();
    let before: Vec<(PathBuf, Vec<u8>)> =
        ["DSC0001.JPG", "DSC0002.JPG", "DSC0003.JPG"].iter().map(|n| (day.join(n), std::fs::read(day.join(n)).unwrap())).collect();
    let vision = || crate::faces::Engine::load_forced(Some("vision")).ok_or_else(|| anyhow::anyhow!("Vision runs on every supported Mac"));
    let mut a = Recognizer::from_graph(Model::SFace, "toy-a", toy_model(1, 128)).unwrap();
    let mut seen = vec![];
    let r = index_with(lib, &mut a, None, vision, None, |d, t| {
        seen.push((d, t));
        true
    })
    .unwrap();
    assert_eq!((r.photos, r.faces, r.persons), (3, 2, 1), "{r:?}");
    assert_eq!(seen.last(), Some(&(3, 3)));
    let st = Store::open(lib).unwrap();
    let who = persons(&st).unwrap();
    assert_eq!(who.len(), 1);
    assert_eq!(who[0].photos, 2);
    st.rename(who[0].id, Some("Neil")).unwrap();
    let crop = decode_crop(&st.crop(who[0].cover.unwrap()).unwrap()).unwrap();
    assert_eq!(crop.dimensions(), (align::SIDE, align::SIDE));
    // Nothing new: no detector needed.
    let r = index_with(lib, &mut a, None, || anyhow::bail!("not needed"), None, |_, _| true).unwrap();
    assert_eq!((r.photos, r.reembedded), (0, 0));
    // Another model: the crops are embedded again, no photo is looked at, the name stays.
    let mut b = Recognizer::from_graph(Model::ArcFace, "toy-b", toy_model(99, 512)).unwrap();
    let r = index_with(lib, &mut b, None, || anyhow::bail!("photos aren't read again"), None, |_, _| true).unwrap();
    assert_eq!((r.photos, r.reembedded, r.persons), (0, 2, 1), "{r:?}");
    let st = Store::open(lib).unwrap();
    assert!(st.faces().unwrap().iter().all(|f| f.model == "toy-b" && f.vec.as_ref().is_some_and(|v| v.len() == 512)));
    assert_eq!(persons(&st).unwrap()[0].name.as_deref(), Some("Neil"));
    for (p, bytes) in before {
        assert_eq!(std::fs::read(&p).unwrap(), bytes, "{} was changed", p.display());
    }
    // Forget all faces: nothing about faces is left.
    drop(st);
    store::forget_all(lib).unwrap();
    assert!(!Store::path(lib).exists());
}

/// Sync carries photos and the per-photo marks, never the People database (faces, vectors,
/// crops, names): it isn't a media file, it's in `.siftshot`, and it isn't a per-photo file.
#[test]
fn sync_never_sends_faces() {
    let d = tempfile::tempdir().unwrap();
    let s = Store::open(d.path()).unwrap();
    let p = store::tests_photo(d.path(), "2026/2026-01-01/a.jpg");
    s.put_photo(&p, "test", "m", vec![new_face(0.1, near(0, 1))]).unwrap();
    assert!(Store::path(d.path()).exists());
    let sent = crate::sync::media_files(d.path());
    assert_eq!(sent, vec![p]);
    assert!(!crate::library::PER_PHOTO.contains(&store::DB));
}

/// The people lock survives a process started by another thread at the wrong moment: that child
/// holds a copy of the open lock file from fork until exec (made here with `try_clone`, which shares
/// the open file the same way), so a run right after the last one waits those milliseconds instead
/// of saying another siftshot is busy. A lock held for real still refuses.
#[test]
fn the_people_lock_waits_out_a_momentary_copy() {
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("people.lock");
    let first = std::fs::File::create(&path).unwrap();
    first.try_lock().unwrap();
    let copy = first.try_clone().unwrap(); // what a forked child holds until it execs
    drop(first);
    let releaser = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        drop(copy);
    });
    let next = std::fs::File::create(&path).unwrap();
    assert!(next.try_lock().is_err(), "the copy still holds it");
    assert!(lock_soon(&next), "taken once the copy is gone");
    releaser.join().unwrap();
    let other = std::fs::File::create(&path).unwrap();
    assert!(!lock_soon(&other), "held for real: refused");
}
