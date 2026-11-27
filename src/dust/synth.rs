//! Synthetic dusty photos with known specks, and the residual measures that prove removal: used
//! by the tests, `examples/dustsheet.rs` (contact sheet) and `examples/dustbench.rs`.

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
        (0..4).map(|_| self.f()).sum::<f32>() - 2.0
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
        // Shot noise: the light that got past the dust is what is counted, so its noise grows
        // (relatively) where a speck darkens (1 % at mid grey, √signal).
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
