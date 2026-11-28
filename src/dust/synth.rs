//! Synthetic dusty photos with known specks, and the residual measures that prove removal: used
//! by the tests, `examples/dustsheet.rs` (contact sheet) and `examples/dustbench.rs`.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "synthetic test and benchmark images only")]

use image::RgbImage;

/// A speck as rendered: centre and half-depth radius in px, share of light taken, hardness.
#[derive(Debug, Clone, Copy)]
pub struct Truth {
    pub x: f32,
    pub y: f32,
    pub r: f32,
    pub depth: f32,
    pub hard: f32,
}

/// A hair: a straight segment (px), half-depth half-width `r`, share of light taken at its axis.
#[derive(Debug, Clone, Copy)]
pub struct Hair {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub r: f32,
    pub depth: f32,
}

impl Hair {
    /// Distance from a point to the segment.
    pub fn dist(&self, x: f32, y: f32) -> f32 {
        let (dx, dy) = (self.x1 - self.x0, self.y1 - self.y0);
        let t = (((x - self.x0) * dx + (y - self.y0) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        (x - self.x0 - t * dx).hypot(y - self.y0 - t * dy)
    }
}

/// Small deterministic noise.
pub struct Rng(pub u64);
impl Rng {
    pub fn f(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
    pub fn gauss(&mut self) -> f32 {
        // Written out (the same sums in the same order as summing four draws): this runs a dozen
        // times per synthetic pixel, and iterator adapters are slow in unoptimised test builds.
        let a = self.f();
        let b = self.f();
        let c = self.f();
        let d = self.f();
        a + b + c + d - 2.0
    }
    /// The step `f` takes, which is linear over GF(2): `x ↦ M·x`, as M's 64 columns.
    fn step_cols() -> [u64; 64] {
        std::array::from_fn(|i| {
            let mut r = Rng(1 << i);
            r.f();
            r.0
        })
    }
    /// The generator `n` draws ahead (jump-ahead by powers of the step matrix), so the rows of a
    /// picture can be drawn in parallel with exactly the numbers one generator would give them.
    fn jump(n: u64) -> [u64; 64] {
        let apply = |m: &[u64; 64], x: u64| (0..64).filter(|i| x >> i & 1 == 1).fold(0, |a, i| a ^ m[i]);
        let compose = |a: &[u64; 64], b: &[u64; 64]| std::array::from_fn(|i| apply(a, b[i]));
        let (mut out, mut p, mut n): ([u64; 64], [u64; 64], u64) = (std::array::from_fn(|i| 1 << i), Rng::step_cols(), n);
        while n > 0 {
            if n & 1 == 1 {
                out = compose(&p, &out);
            }
            p = compose(&p, &p);
            n >>= 1;
        }
        out
    }
}

/// A photo `w`×`h`: a smooth sky gradient (strong, bluish) over the top `sky` share, busy
/// texture below, 1 % noise, specks multiplied in linear light, sRGB 8-bit. The same `seed` gives
/// the same noise whatever the specks, so `scene(.., &[])` is the clean truth of `scene(.., s)`.
pub fn scene(w: u32, h: u32, seed: u64, specks: &[Truth], sky: f32) -> RgbImage {
    scene_with(w, h, seed, specks, &[], sky)
}

/// [`scene`] with hairs too.
pub fn scene_with(w: u32, h: u32, seed: u64, specks: &[Truth], hairs: &[Hair], sky: f32) -> RgbImage {
    use rayon::prelude::*;
    // One generator drawn in raster order: a sky pixel takes 12 draws (3 × gauss), a texture
    // pixel 13. Each row starts from the state that order gives it (jumped to), so rows are
    // rendered in parallel and the picture is the same, bit for bit, as drawing them in turn.
    let is_sky = |y: u32| y as f32 <= h as f32 * sky;
    let (jump_sky, jump_tex) = (Rng::jump(12 * w as u64), Rng::jump(13 * w as u64));
    let mut starts = Vec::with_capacity(h as usize);
    let mut st = seed * 7919 + 1;
    for y in 0..h {
        starts.push(st);
        let m = if is_sky(y) { &jump_sky } else { &jump_tex };
        st = (0..64).filter(|i| st >> i & 1 == 1).fold(0, |a, i| a ^ m[i]);
    }
    // A speck multiplies by exp(−a·P(ρ)); far enough out a·P(ρ) < 2⁻⁴⁰ and that factor is
    // exactly 1.0, so pixels beyond that radius skip it (same result, a fraction of the work).
    let reach2: Vec<f32> = specks
        .iter()
        .map(|s| {
            let a = -(1.0 - s.depth).ln();
            if !(a.is_finite() && a >= 0.0 && s.hard >= 0.25) {
                return f32::INFINITY;
            }
            // P(ρ) = 2^(−ρ^(2·hard)) < 2⁻⁴⁰/a  ⇐  ρ^(2·hard) > 40 + log2(max(a, 1)) (+1 for slack).
            let rho = (41.0 + a.max(1.0).log2()).powf(1.0 / (2.0 * s.hard));
            (rho * s.r).powi(2)
        })
        .collect();
    let mut buf = vec![0u8; w as usize * h as usize * 3];
    buf.par_chunks_mut((w as usize * 3).max(1)).zip(starts).enumerate().for_each(|(y, (row, st))| {
        let mut rng = Rng(st);
        let y = y as u32;
        for x in 0..w {
            let (fx, fy) = (x as f32, y as f32);
            let mut l = 0.25 + 0.45 * fx / w as f32 + 0.2 * fy / h as f32;
            if !is_sky(y) {
                l = 0.18 + 0.12 * ((fx * 0.37).sin() * (fy * 0.29).cos()) + 0.1 * rng.f();
            }
            for (s, r2) in specks.iter().zip(&reach2) {
                let (dx, dy) = (fx + 0.5 - s.x, fy + 0.5 - s.y);
                if dx * dx + dy * dy > *r2 {
                    continue;
                }
                let rho = dx.hypot(dy) / s.r;
                l *= (-(-(1.0 - s.depth).ln()) * super::profile(rho, s.hard)).exp();
            }
            for hr in hairs {
                let rho = hr.dist(fx + 0.5, fy + 0.5) / hr.r;
                l *= (-(-(1.0 - hr.depth).ln()) * super::profile(rho, 1.0)).exp();
            }
            // Shot noise: the light that got past the dust is what is counted, so its noise grows
            // (relatively) where a speck darkens (1 % at mid grey, √signal).
            let mut enc = |v: f32| {
                let v = (v + 0.01 * (0.5 * v.max(0.0)).sqrt() * rng.gauss()).clamp(0.0, 1.0);
                (super::remove::lin_to_srgb(v) * 255.0).round() as u8
            };
            let px = [enc(l * 0.8), enc(l), enc(l * 1.25)];
            row[x as usize * 3..x as usize * 3 + 3].copy_from_slice(&px);
        }
    });
    RgbImage::from_raw(w, h, buf).expect("w × h × 3 bytes")
}

/// The reference renderer [`scene_with`] must match bit for bit (one generator, pixel by pixel).
#[cfg(test)]
fn scene_serial(w: u32, h: u32, seed: u64, specks: &[Truth], hairs: &[Hair], sky: f32) -> RgbImage {
    let mut rng = Rng(seed * 7919 + 1);
    RgbImage::from_fn(w, h, |x, y| {
        let (fx, fy) = (x as f32, y as f32);
        let mut l = 0.25 + 0.45 * fx / w as f32 + 0.2 * fy / h as f32;
        if fy > h as f32 * sky {
            l = 0.18 + 0.12 * ((fx * 0.37).sin() * (fy * 0.29).cos()) + 0.1 * rng.f();
        }
        for s in specks {
            let rho = (fx + 0.5 - s.x).hypot(fy + 0.5 - s.y) / s.r;
            l *= (-(-(1.0 - s.depth).ln()) * super::profile(rho, s.hard)).exp();
        }
        for hr in hairs {
            let rho = hr.dist(fx + 0.5, fy + 0.5) / hr.r;
            l *= (-(-(1.0 - hr.depth).ln()) * super::profile(rho, 1.0)).exp();
        }
        let mut enc = |v: f32| {
            let v = (v + 0.01 * (0.5 * v.max(0.0)).sqrt() * rng.gauss()).clamp(0.0, 1.0);
            (super::remove::lin_to_srgb(v) * 255.0).round() as u8
        };
        image::Rgb([enc(l * 0.8), enc(l), enc(l * 1.25)])
    })
}

/// How far a fixed photo is from the clean one around a speck, in 8-bit levels (green).
#[derive(Debug, Clone, Copy, Default)]
pub struct Residual {
    /// Mean signed error inside the half-depth radius (a dark or bright core).
    pub core_bias: f32,
    /// RMS error inside the radius (noise included).
    pub core_rms: f32,
    /// Largest |mean signed error| over rings 1–3 radii wide (0.5 r bins): a visible ring or halo.
    pub ring_bias: f32,
    /// RMS error over 1–3 radii.
    pub ring_rms: f32,
}

pub fn residual(clean: &RgbImage, img: &RgbImage, s: &Truth) -> Residual {
    let reach = (3.0 * s.r).ceil() as i64 + 1;
    let mut bins = [(0f32, 0f32); 6];
    let (mut core, mut core_sq, mut nc, mut ring_sq, mut nr) = (0f32, 0f32, 0f32, 0f32, 0f32);
    for dy in -reach..=reach {
        for dx in -reach..=reach {
            let (x, y) = (s.x.floor() as i64 + dx, s.y.floor() as i64 + dy);
            if x < 0 || y < 0 || x >= clean.width() as i64 || y >= clean.height() as i64 {
                continue;
            }
            let rho = (x as f32 + 0.5 - s.x).hypot(y as f32 + 0.5 - s.y) / s.r;
            let e = img.get_pixel(x as u32, y as u32)[1] as f32 - clean.get_pixel(x as u32, y as u32)[1] as f32;
            if rho < 1.0 {
                core += e;
                core_sq += e * e;
                nc += 1.0;
            } else if rho < 3.0 {
                let b = ((rho - 1.0) / 0.5 + 0.0) as usize;
                if b < 4 {
                    bins[b].0 += e;
                    bins[b].1 += 1.0;
                }
                ring_sq += e * e;
                nr += 1.0;
            }
        }
    }
    Residual {
        core_bias: core / nc.max(1.0),
        core_rms: (core_sq / nc.max(1.0)).sqrt(),
        ring_bias: bins.iter().filter(|b| b.1 > 0.0).map(|b| (b.0 / b.1).abs()).fold(0.0, f32::max),
        ring_rms: (ring_sq / nr.max(1.0)).sqrt(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The parallel renderer gives exactly the serial one's pixels (row jump-ahead, skipped far
    /// speck tails), with specks of every hardness and depth the tests use, hairs, all sky, all
    /// texture, and sizes that don't divide evenly.
    #[test]
    fn rows_in_parallel_draw_the_same_picture() {
        let specks = [
            Truth { x: 40.3, y: 30.2, r: 0.9, depth: 0.25, hard: 1.0 },
            Truth { x: 120.6, y: 50.1, r: 12.0, depth: 0.08, hard: 2.0 },
            Truth { x: 90.2, y: 20.7, r: 30.0, depth: 0.03, hard: 1.0 },
            Truth { x: 60.0, y: 80.4, r: 2.5, depth: 0.9, hard: 4.0 },
        ];
        let hair = Hair { x0: 10.0, y0: 70.0, x1: 150.0, y1: 95.0, r: 1.2, depth: 0.1 };
        for (w, h, sky) in [(161, 101, 0.55), (97, 63, 0.0), (64, 40, 1.0)] {
            for seed in [0, 3, 77] {
                assert!(scene_with(w, h, seed, &specks, &[hair], sky) == scene_serial(w, h, seed, &specks, &[hair], sky));
                assert!(scene(w, h, seed, &[], sky) == scene_serial(w, h, seed, &[], &[], sky));
            }
        }
        // And one at the size the dust tests render (900×600, wide soft blobs and small deep ones).
        let big =
            [Truth { x: 150.3, y: 100.2, r: 2.9, depth: 0.25, hard: 1.0 }, Truth { x: 790.4, y: 150.0, r: 50.0, depth: 0.004, hard: 1.0 }];
        assert!(scene(900, 600, 9, &big, 0.55) == scene_serial(900, 600, 9, &big, &[], 0.55));
    }
}
