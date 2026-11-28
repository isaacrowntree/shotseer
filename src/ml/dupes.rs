//! Near-duplicates across a whole library: shots that look the same (SigLIP vectors) and were
//! taken close together (shot time), wherever they are filed: a burst split over two folders, the
//! phone's copy of a camera shot, a re-import under another name. Each group suggests the one to
//! keep by the culling score (sharpness, eyes, faces, aesthetics).
//!
//! Shots are swept in time order with a sliding window, so the cost is linear in the library
//! (each shot is compared only with those taken within the window) and memory holds one window
//! of vectors.

use super::*;
use std::collections::VecDeque;

#[derive(Debug, Clone, Copy)]
pub struct DupOptions {
    /// Shots further apart than this aren't compared.
    pub window_ms: i64,
    /// Cosine at which two shots count as the same picture.
    pub min_cos: f32,
}

impl Default for DupOptions {
    fn default() -> Self {
        // Measured on bursts (2026-11): the same moment re-framed scores 0.95–0.99; the next
        // pose or a turned head 0.88–0.93.
        DupOptions { window_ms: 120_000, min_cos: 0.95 }
    }
}

/// A group of near-duplicate shots.
#[derive(Debug, Clone, Serialize, specta::Type)]
pub struct DupGroup {
    /// Each shot as its file (library-relative), in time order.
    pub members: Vec<String>,
    /// The one to keep (index into `members`).
    pub best: usize,
    /// How alike the least-alike linked pair is (cosine).
    pub similarity: f32,
}

fn find(p: &mut [usize], mut i: usize) -> usize {
    while p[i] != i {
        p[i] = p[p[i]];
        i = p[i];
    }
    i
}

/// Groups of indexes into `items` ((time in ms, vector)), each of two or more, in time order.
/// Items without a vector are never grouped. Returns (members, weakest link).
pub fn group_near_duplicates(items: &[(i64, Option<Vec<f32>>)], o: DupOptions) -> Vec<(Vec<usize>, f32)> {
    let mut order: Vec<usize> = (0..items.len()).filter(|&i| items[i].1.is_some()).collect();
    order.sort_by_key(|&i| items[i].0);
    let mut parent: Vec<usize> = (0..items.len()).collect();
    let mut link = vec![1f32; items.len()];
    let mut window: VecDeque<usize> = VecDeque::new();
    for &i in &order {
        let (t, Some(v)) = (&items[i].0, &items[i].1) else { continue };
        while window.front().is_some_and(|&j| t - items[j].0 > o.window_ms) {
            window.pop_front();
        }
        for &j in &window {
            let Some(w) = items[j].1.as_ref() else { continue };
            let c = cosine(v, w);
            if c >= o.min_cos {
                let (a, b) = (find(&mut parent, i), find(&mut parent, j));
                let w = link[a].min(link[b]).min(c);
                if a != b {
                    parent[a] = b;
                }
                link[b] = w;
            }
        }
        window.push_back(i);
    }
    let mut groups: std::collections::BTreeMap<usize, Vec<usize>> = Default::default();
    for &i in &order {
        let r = find(&mut parent, i);
        groups.entry(r).or_default().push(i);
    }
    let mut out: Vec<(Vec<usize>, f32)> =
        groups.into_iter().filter(|(_, m)| m.len() > 1).map(|(r, m)| (m, link[find(&mut parent, r)])).collect();
    out.sort_by_key(|(m, _)| items[m[0]].0);
    out
}

/// The member to keep: the best culling score (cached measurements, else measured now without
/// faces); the first when none can be measured.
pub fn keep_best(paths: &[PathBuf], cache: &mut crate::cull::Cache) -> usize {
    let signals = crate::cull::measure_all_with(paths, cache, None);
    if signals.iter().all(Option::is_none) {
        return 0;
    }
    let r = crate::cull::analyse(&signals, &crate::cull::Options::default());
    (0..paths.len())
        .filter(|&i| signals[i].is_some())
        .max_by(|&a, &b| r.verdicts[a].score.total_cmp(&r.verdicts[b].score).then(b.cmp(&a)))
        .unwrap_or(0)
}

/// Near-duplicate groups across the library in `cat` (its catalog), with the shot to keep.
pub fn library_near_duplicates(library: &Path, cat: &crate::catalog::Catalog, o: DupOptions) -> Result<Vec<DupGroup>> {
    let store = Store::open(library)?;
    // One analysed file per shot: whichever of its files the index embedded (raw preferred).
    let mut rels = Vec::new();
    let mut items = Vec::new();
    for (_, files) in cat.shots() {
        let Some((r, v)) = files.iter().find_map(|r| Some((r, store.vector(&r.rel)?))) else { continue };
        let Ok(t) = chrono::NaiveDateTime::parse_from_str(&r.taken, "%Y-%m-%dT%H:%M:%S") else { continue };
        rels.push(r.rel.clone());
        items.push((t.and_utc().timestamp_millis(), Some(v)));
    }
    let groups = group_near_duplicates(&items, o);
    drop(items);
    let mut cache = crate::cull::Cache::load();
    let out = groups
        .into_iter()
        .map(|(m, sim)| {
            let members: Vec<String> = m.iter().map(|&i| rels[i].clone()).collect();
            let paths: Vec<PathBuf> = members.iter().map(|r| library.join(r)).collect();
            let best = keep_best(&paths, &mut cache);
            DupGroup { members, best, similarity: sim }
        })
        .collect();
    cache.save();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(seed: u64, wobble: f32) -> Option<Vec<f32>> {
        let mut s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut x: Vec<f32> = (0..DIM)
            .map(|_| {
                s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                (s >> 40) as f32 / (1u64 << 24) as f32 - 0.5
            })
            .collect();
        x[0] += wobble;
        let n = x.iter().map(|a| a * a).sum::<f32>().sqrt();
        x.iter_mut().for_each(|a| *a /= n);
        Some(x)
    }

    #[test]
    fn alike_and_close_in_time_group_others_do_not() {
        let items = vec![
            (0, v(1, 0.0)),
            (5_000, v(1, 0.5)),   // same picture 5 s later
            (10_000, v(2, 0.0)),  // something else in between
            (100_000, v(1, 1.0)), // same picture, still inside the window of the 5 s one
            (900_000, v(1, 0.0)), // same picture 15 min later: not compared
            (1_000, None),        // not analysed
            (1_500, v(3, 0.0)),
            (1_600, v(3, 0.2)),
        ];
        let g = group_near_duplicates(&items, DupOptions::default());
        let m: Vec<Vec<usize>> = g.iter().map(|(m, _)| m.clone()).collect();
        assert_eq!(m, vec![vec![0, 1, 3], vec![6, 7]]);
        assert!(g.iter().all(|(_, s)| *s >= 0.95 && *s <= 1.0));
    }

    #[test]
    fn chains_link_through_the_window() {
        // Each step is within the window of the previous, and alike: one group.
        let items: Vec<(i64, Option<Vec<f32>>)> = (0..5).map(|i| (i * 100_000, v(9, 0.1 * i as f32))).collect();
        let g = group_near_duplicates(&items, DupOptions::default());
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].0, vec![0, 1, 2, 3, 4]);
    }

    #[test]
    fn keep_best_prefers_the_sharper_frame() {
        let d = tempfile::tempdir().unwrap();
        // The same scene, sharp and blurred.
        let mut img = image::RgbImage::new(256, 256);
        for (x, y, p) in img.enumerate_pixels_mut() {
            let on = ((x / 8) + (y / 8)) % 2 == 0;
            *p = image::Rgb(if on { [220, 200, 180] } else { [40, 50, 60] });
        }
        let blurred = image::imageops::blur(&img, 6.0);
        let (a, b) = (d.path().join("blurred.jpg"), d.path().join("sharp.jpg"));
        blurred.save(&a).unwrap();
        img.save(&b).unwrap();
        let mut cache = crate::cull::Cache::load_from(&d.path().join("cull.json"));
        assert_eq!(keep_best(&[a, b], &mut cache), 1);
    }
}
