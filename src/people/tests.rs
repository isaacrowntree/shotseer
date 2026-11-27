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
