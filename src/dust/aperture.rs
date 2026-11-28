//! How a speck changes with the aperture. Dust sits a little in front of the sensor, so its shadow
//! is the dust blurred by the cone of light, whose width goes as 1/N: radius
//! `r(N) ≈ √(a0² + (k/N)²)` (`a0` the dust itself, `k` the blur at f/1). The light it takes is
//! the same at every aperture, only spread wider, so `A·r²` (log darkening × area, `A = −ln T`)
//! is conserved. From the narrow-aperture shots where a speck is easy to see this predicts the
//! faint wide blob it makes at f/1.8–2.8, and says when it is too faint to bother with.

use serde::{Deserialize, Serialize};

/// Below this share of light taken a spot isn't worth taking out (well under a visible step on a
/// smooth sky; also where an 8-bit JPEG stops showing it).
pub const MIN_DEPTH: f32 = 0.005;

/// The blur `k` (fraction of the long edge × f-number) assumed when a speck was only seen at one
/// aperture: ~1.5 mm of filter stack over a 36 mm sensor (`t / 2W`), as the real A7 V specks
/// (r 0.28–0.57 % at f/4.5–8) suggest.
pub const K_PRIOR: f32 = 0.022;

/// A speck's aperture model (radii as fractions of the long edge).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct Aperture {
    /// Size of the dust itself.
    pub a0: f32,
    /// Blur at f/1 (radius × N).
    pub k: f32,
    /// `A·r²`: log darkening × radius², the same at every aperture.
    pub mass: f32,
    /// Hardness seen at narrow apertures (wide ones soften towards a Gaussian).
    pub hard: f32,
    /// The narrowest aperture it was seen at: beyond it the dust's own size decides the shape,
    /// which the wider ones can't tell (a guess, so not predicted: `sure_at`).
    #[serde(default)]
    pub n_hi: f32,
}

impl Aperture {
    /// Fit from (f-number, radius, depth, hardness) of the photos that show a speck.
    pub fn fit(obs: &[(f32, f32, f32, f32)]) -> Option<Aperture> {
        let obs: Vec<(f32, f32, f32, f32)> =
            obs.iter().copied().filter(|o| o.0.is_finite() && o.0 > 0.5 && o.1 > 0.0 && o.2 > 0.0 && o.2 < 1.0).collect();
        if obs.is_empty() {
            return None;
        }
        let med = |mut v: Vec<f32>| {
            v.sort_by(f32::total_cmp);
            v[v.len() / 2]
        };
        let mass = med(obs.iter().map(|o| -(1.0 - o.2).ln() * o.1 * o.1).collect());
        let hard = med(obs.iter().map(|o| o.3).collect());
        // r² = a0² + k²·(1/N²): a line in x = 1/N².
        let xs: Vec<f32> = obs.iter().map(|o| 1.0 / (o.0 * o.0)).collect();
        let ys: Vec<f32> = obs.iter().map(|o| o.1 * o.1).collect();
        let n = xs.len() as f32;
        let (mx, my) = (xs.iter().sum::<f32>() / n, ys.iter().sum::<f32>() / n);
        let sxx: f32 = xs.iter().map(|x| (x - mx).powi(2)).sum();
        let sxy: f32 = xs.iter().zip(&ys).map(|(x, y)| (x - mx) * (y - my)).sum();
        // Apertures spread enough (f/2.8 and f/8 differ by 8× in x) to tell dust size from blur?
        let spread = xs.iter().copied().fold(0f32, f32::max) / xs.iter().copied().fold(f32::MAX, f32::min);
        let (a0sq, ksq) = if spread > 2.0 && sxx > 0.0 {
            let k2 = (sxy / sxx).max(0.0);
            let a2 = my - k2 * mx;
            if a2 < 0.0 { (0.0, my / mx) } else { (a2, k2) }
        } else {
            // One aperture: blur from the prior, the rest is the dust's own size.
            let k2 = K_PRIOR * K_PRIOR;
            let a2 = my - k2 * mx;
            if a2 < 0.0 { (0.0, my / mx) } else { (a2, k2) }
        };
        let n_hi = obs.iter().map(|o| o.0).fold(0f32, f32::max);
        Some(Aperture { a0: a0sq.sqrt(), k: ksq.sqrt(), mass, hard, n_hi })
    }

    /// Radius (fraction of the long edge) and depth (share of light) at f-number `n`.
    pub fn at(&self, n: f32) -> (f32, f32) {
        let n = if n.is_finite() && n > 0.5 { n } else { 8.0 };
        let r = (self.a0 * self.a0 + (self.k / n).powi(2)).sqrt().max(1e-5);
        let a = self.mass / (r * r);
        (r, 1.0 - (-a).exp())
    }

    /// Hardness at `n`: the narrow-aperture shape, softening to a Gaussian (1) as blur dominates.
    pub fn hard_at(&self, n: f32) -> f32 {
        let (r, _) = self.at(n);
        let dust = (self.a0 / r).clamp(0.0, 1.0);
        1.0 + (self.hard - 1.0).max(0.0) * dust
    }

    /// Can it be predicted at `n`? Towards wider apertures the blur dominates and the shape is
    /// known; more than a stop beyond the narrowest seen it isn't (f/32 from f/18: no).
    pub fn sure_at(&self, n: f32) -> bool {
        let n = if n.is_finite() && n > 0.5 { n } else { 8.0 };
        n <= self.n_hi * 1.5
    }

    /// Worth taking out at `n`?
    pub fn visible_at(&self, n: f32) -> bool {
        self.at(n).1 >= MIN_DEPTH
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovers_size_and_blur_from_two_apertures_and_conserves_darkening() {
        let (a0, k, d8) = (0.0008f32, 0.03f32, 0.12f32);
        let r = |n: f32| (a0 * a0 + (k / n).powi(2)).sqrt();
        let mass = -(1.0 - d8).ln() * r(8.0).powi(2);
        let obs: Vec<_> = [8.0, 11.0, 2.8, 8.0, 4.0].iter().map(|&n| (n, r(n), 1.0 - (-mass / r(n).powi(2)).exp(), 1.5)).collect();
        let m = Aperture::fit(&obs).unwrap();
        assert!((m.a0 - a0).abs() < 1e-4 && (m.k - k).abs() < 1e-3, "{m:?}");
        let (r2, d2) = m.at(2.0);
        assert!((r2 - r(2.0)).abs() < 2e-4, "{r2} vs {}", r(2.0));
        // At f/2 the same light is spread over a disc 13× the area: depth falls to ~1 %.
        assert!(d2 < 0.02 && d2 > 0.005, "{d2}");
        assert!(!m.visible_at(1.2), "{:?}", m.at(1.2));
        assert!(m.hard_at(2.0) < m.hard_at(16.0));
    }

    #[test]
    fn one_aperture_falls_back_to_the_prior_blur() {
        let m = Aperture::fit(&[(8.0, 0.003, 0.1, 1.0), (8.0, 0.0032, 0.09, 1.0), (8.0, 0.0029, 0.1, 1.0)]).unwrap();
        assert!((m.k - K_PRIOR).abs() < 1e-6);
        let (r8, d8) = m.at(8.0);
        assert!((r8 - 0.003).abs() < 2e-4 && (d8 - 0.1).abs() < 0.01, "{r8} {d8}");
        assert!(m.at(2.0).0 > 2.0 * r8);
    }
}
