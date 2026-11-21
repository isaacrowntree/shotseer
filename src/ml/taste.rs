//! Taste: a logistic model trained on your own picks.

use super::*;

// ---------- taste: a logistic model trained on your own picks ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Taste {
    pub w: Vec<f32>,
    pub b: f32,
    pub trained_on: usize,
    pub picks: usize,
}

impl Taste {
    /// Fit on (embedding, picked) with class balancing and L2, by plain gradient descent.
    pub fn train(x: &[Vec<f32>], y: &[bool]) -> Taste {
        let n = x.len().max(1) as f32;
        let pos = y.iter().filter(|v| **v).count().max(1) as f32;
        let (wp, wn) = (0.5 * n / pos, 0.5 * n / (n - pos).max(1.0));
        let mut w = vec![0f32; DIM];
        let mut b = 0f32;
        let (lr, l2) = (0.5f32, 1e-3f32);
        for _ in 0..300 {
            let mut gw = vec![0f32; DIM];
            let mut gb = 0f32;
            for (xi, &yi) in x.iter().zip(y) {
                let z: f32 = xi.iter().zip(&w).map(|(a, b)| a * b).sum::<f32>() + b;
                let p = 1.0 / (1.0 + (-z).exp());
                let g = (p - yi as u8 as f32) * if yi { wp } else { wn };
                for (gwj, xij) in gw.iter_mut().zip(xi) {
                    *gwj += g * xij;
                }
                gb += g;
            }
            for (wj, gj) in w.iter_mut().zip(&gw) {
                *wj -= lr * (gj / n + l2 * *wj);
            }
            b -= lr * gb / n;
        }
        Taste { w, b, trained_on: x.len(), picks: y.iter().filter(|v| **v).count() }
    }

    pub fn score(&self, emb: &[f32]) -> f32 {
        emb.iter().zip(&self.w).map(|(a, b)| a * b).sum::<f32>() + self.b
    }

    pub fn path(library: &Path) -> PathBuf {
        library.join(crate::library::STATE_DIR).join("taste.json")
    }
    pub fn load(library: &Path) -> Option<Taste> {
        serde_json::from_slice(&std::fs::read(Self::path(library)).ok()?).ok()
    }
    pub fn save(&self, library: &Path) -> Result<()> {
        Ok(std::fs::write(Self::path(library), serde_json::to_vec(self)?)?)
    }
}

/// One shot of a culled day: its embedding, whether you picked it, and when it was taken (ms), if known.
pub(super) type DayShot = (Vec<f32>, bool, Option<i64>);

/// The shots of a day that teach the taste model: every pick, and the non-picks that aren't a
/// sibling of a pick. Choosing one frame of a moment doesn't mean its near-identical siblings were
/// bad, so only frames from moments you skipped count as "not chosen". Siblings: within 3 s of a
/// pick (only when both have a capture time) or looking nearly the same.
pub(super) fn teaching_shots(rows: &[DayShot]) -> Vec<usize> {
    let picks: Vec<&DayShot> = rows.iter().filter(|r| r.1).collect();
    (0..rows.len())
        .filter(|&i| {
            let r = &rows[i];
            r.1 || !picks.iter().any(|p| {
                let same_moment = matches!((p.2, r.2), (Some(a), Some(b)) if (a - b).abs() <= 3000);
                same_moment || cosine(&p.0, &r.0) >= 0.92
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(i: usize) -> Vec<f32> {
        let mut v = vec![0f32; DIM];
        v[i] = 1.0;
        v
    }

    #[test]
    fn untimed_shots_are_judged_by_look_alone() {
        let rows: Vec<DayShot> = vec![
            (unit(0), true, None),  // an untimed pick
            (unit(1), false, None), // untimed, different: a real negative
            (unit(0), false, None), // untimed, same look: a sibling
            (unit(2), true, Some(10_000)),
            (unit(3), false, Some(11_000)), // within 3 s of a timed pick: a sibling
            (unit(4), false, Some(60_000)), // timed, far, different: a negative
            (unit(5), false, Some(0)),      // timed, but the untimed pick says nothing about time
        ];
        assert_eq!(teaching_shots(&rows), vec![0, 1, 3, 5, 6]);
    }
}
