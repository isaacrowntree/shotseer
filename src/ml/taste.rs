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
