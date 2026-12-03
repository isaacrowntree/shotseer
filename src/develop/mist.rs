//! Process 4's Mist (stream MIST): a Tiffen Black Pro-Mist filter, on the whole developed picture.
//! Mirrored in `src/develop/gpu` (the Edit view's shaders) (its mist passes).
//!
//! The filter scatters a fixed share of the light that passes through it, so a source glows in
//! proportion to its brightness: bright points bloom, mid-tones barely do, and the black room stays
//! black (the *black* filter's difference from the white one, which lifts the shadows). Three steps,
//! in linear light on the developed picture (8-bit, after every other tool), at `k` = mist / 100:
//!
//! 1. **Micro-diffusion**: the luminance `Y` moves toward its blur `B` (sigma `mist_micro_radius` ×
//!    the long edge) by `mist_micro × k × mid`, `mid = clamp(6Y) · clamp(3(1 − Y))`, every channel
//!    scaled by one factor (hue kept): pores, fine texture and sharpening halos soften, the deep
//!    shadows and the brights are left alone.
//! 2. **Halation**: the light of each pixel whose brightest channel `m` is above the knee,
//!    `hi = clamp((m − knee) / (1 − knee))^1.5 · rgb` (so its colour is kept), blurred at two radii and mixed (`near_share` : 1 − it), less a faint veil (so a big bright area
//!    doesn't grey the whole room), is added × `mist_glow × k`: the glow keeps its source's colour.
//! 3. **Highlight compression**: `v / (1 + mist_compress × k × v)`: a softer roll into the brights.
//!
//! Every blur is a grid whose long edge is a fixed number of cells (fewer when the output is
//! smaller) blurred by a Gaussian whose sigma is a share of that long edge, sampled bilinearly
//! (as `presence`'s), so a preview and a full-size export look the same.

use super::Process;
use super::presence::{blur, grid_dims};
use image::RgbImage;
use rayon::prelude::*;

const LUM: [f32; 3] = [0.2126, 0.7152, 0.0722];

fn srgb_to_lin(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

/// What blooms of a pixel (linear light): all of it, by how far its brightest channel is above the
/// knee, so the glow has the source's colour (a per-channel knee would turn a magenta light's glow red).
#[inline]
fn hot(c: [f32; 3], knee: f32) -> [f32; 3] {
    let m = c[0].max(c[1]).max(c[2]);
    let w = ((m - knee) / (1.0 - knee)).clamp(0.0, 1.0).powf(1.5);
    c.map(|v| v * w)
}

/// `N` quantities averaged on a grid, blurred, ready to sample at an output pixel (`halation`'s too).
pub(super) struct Grid<const N: usize> {
    gw: usize,
    gh: usize,
    sx: f32,
    sy: f32,
    data: Vec<[f32; N]>,
}

impl<const N: usize> Grid<N> {
    /// The means of `f` over each cell of a `grid`-cell (long edge) grid of `img` (cell `i` holds the
    /// pixels `x` with `x·gw / w = i`, as `presence`), each quantity blurred by its own sigma (a
    /// share of the grid's long edge), then mixed by `mix` (quantity `i` = Σ `mix[i]`[j] × blurred j).
    pub(super) fn new<const M: usize>(
        img: &RgbImage,
        lin: &[f32; 256],
        grid: u32,
        f: impl Fn([f32; 3]) -> [f32; M] + Sync,
        sigmas: [f32; M],
        mix: [[f32; M]; N],
    ) -> Grid<N> {
        let (w, h) = img.dimensions();
        let (gw, gh) = grid_dims(w, h, grid);
        let (gw, gh) = (gw as usize, gh as usize);
        let edge = |i: usize, n: usize, len: u32| (i as u64 * len as u64).div_ceil(n as u64) as u32;
        let mut sums = vec![[0f32; M]; gw * gh];
        sums.par_chunks_mut(gw).enumerate().for_each(|(j, out)| {
            let (y0, y1) = (edge(j, gh, h), edge(j + 1, gh, h));
            for y in y0..y1 {
                for x in 0..w {
                    let p = img.get_pixel(x, y).0;
                    let q = f([lin[p[0] as usize], lin[p[1] as usize], lin[p[2] as usize]]);
                    let o = &mut out[(x as u64 * gw as u64 / w as u64) as usize];
                    for k in 0..M {
                        o[k] += q[k];
                    }
                }
            }
            for (i, o) in out.iter_mut().enumerate() {
                let n = ((edge(i + 1, gw, w) - edge(i, gw, w)) * (y1 - y0)).max(1) as f32;
                for v in o.iter_mut() {
                    *v /= n;
                }
            }
        });
        let long = gw.max(gh) as f32;
        let blurred: Vec<Vec<f32>> =
            (0..M).map(|k| blur(&sums.iter().map(|s| s[k]).collect::<Vec<_>>(), gw, gh, sigmas[k] * long)).collect();
        let data = (0..gw * gh)
            .map(|c| {
                let mut v = [0f32; N];
                for (i, row) in mix.iter().enumerate() {
                    v[i] = row.iter().zip(&blurred).map(|(m, b)| m * b[c]).sum();
                }
                v
            })
            .collect();
        Grid { gw, gh, sx: gw as f32 / w as f32, sy: gh as f32 / h as f32, data }
    }

    /// Bilinear at output pixel centre (`x`, `y`), edges clamped (as `presence::Level::sample`).
    #[inline]
    pub(super) fn sample(&self, x: f32, y: f32) -> [f32; N] {
        let u = x * self.sx - 0.5;
        let v = y * self.sy - 0.5;
        let (i0, j0) = (u.floor(), v.floor());
        let (fu, fv) = (u - i0, v - j0);
        let ci = |i: f32| (i as i64).clamp(0, self.gw as i64 - 1) as usize;
        let cj = |j: f32| (j as i64).clamp(0, self.gh as i64 - 1) as usize;
        let (a, b) = (ci(i0), ci(i0 + 1.0));
        let (c, d) = (cj(j0), cj(j0 + 1.0));
        let at = |i: usize, j: usize| &self.data[j * self.gw + i];
        let mut o = [0f32; N];
        for (k, o) in o.iter_mut().enumerate() {
            let top = at(a, c)[k] + (at(b, c)[k] - at(a, c)[k]) * fu;
            let bot = at(a, d)[k] + (at(b, d)[k] - at(a, d)[k]) * fu;
            *o = top + (bot - top) * fv;
        }
        o
    }
}

/// Mist at `mist` (0…100) over a developed picture, in place. Nothing when the process has no Mist.
pub fn apply(img: &mut RgbImage, mist: f32, p: &Process) {
    let k = if p.mist_glow > 0.0 { (mist / 100.0).clamp(0.0, 1.0) } else { 0.0 };
    let (w, h) = img.dimensions();
    if k <= 0.0 || w == 0 || h == 0 {
        return;
    }
    let lin: [f32; 256] = std::array::from_fn(|v| srgb_to_lin(v as f32 / 255.0));
    // Linear → the nearest 8-bit code: the 255 midpoints between codes, in linear light.
    let mids: [f32; 255] = std::array::from_fn(|i| srgb_to_lin((i as f32 + 0.5) / 255.0));
    let enc = |v: f32| mids.partition_point(|&m| m < v) as u8;
    let lum = |c: [f32; 3]| LUM[0] * c[0] + LUM[1] * c[1] + LUM[2] * c[2];
    let micro = Grid::<1>::new(img, &lin, p.mist_micro_grid, |c| [lum(c)], [p.mist_micro_radius], [[1.0]]);
    let knee = p.mist_knee;
    let (near, far) = (p.mist_near_share, 1.0 - p.mist_near_share);
    let glow = Grid::<3>::new(
        img,
        &lin,
        p.mist_glow_grid,
        |c| {
            let h = hot(c, knee);
            [h[0], h[1], h[2], h[0], h[1], h[2]]
        },
        [p.mist_near_radius, p.mist_near_radius, p.mist_near_radius, p.mist_far_radius, p.mist_far_radius, p.mist_far_radius],
        [[near, 0.0, 0.0, far, 0.0, 0.0], [0.0, near, 0.0, 0.0, far, 0.0], [0.0, 0.0, near, 0.0, 0.0, far]],
    );
    let (soft, add, squash, veil) = (p.mist_micro * k, p.mist_glow * k, p.mist_compress * k, p.mist_veil);
    let row_len = w as usize * 3;
    img.par_chunks_mut(row_len).enumerate().for_each(|(y, row)| {
        for (x, px) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let mut c = px.map(|v| lin[v as usize]);
            // 1. Micro-diffusion on luminance, mid-tones most, hue kept.
            let l = lum(c);
            if l > 1e-6 {
                let mid = (l * 6.0).clamp(0.0, 1.0) * ((1.0 - l) * 3.0).clamp(0.0, 1.0);
                let b = micro.sample(fx, fy)[0];
                let f = (l + (b - l) * soft * mid) / l;
                c = c.map(|v| v * f);
            }
            // 2. Halation in the source's colour, the faint veil taken off.
            let g = glow.sample(fx, fy);
            for (v, g) in c.iter_mut().zip(g) {
                *v += (g - veil).max(0.0) * add;
            }
            // 3. A softer roll into the brights.
            *px = c.map(|v| enc(v / (1.0 + squash * v)));
        }
    });
}

/// The darkest `share` of pixels' mean luminance (0…255): what "the blacks stay deep" is measured on.
pub fn dark_mean(img: &RgbImage, share: f32) -> f32 {
    let mut l: Vec<f32> = img.pixels().map(|p| LUM[0] * p[0] as f32 + LUM[1] * p[1] as f32 + LUM[2] * p[2] as f32).collect();
    let n = ((l.len() as f32 * share).ceil() as usize).clamp(1, l.len().max(1));
    if l.is_empty() {
        return 0.0;
    }
    l.select_nth_unstable_by(n - 1, f32::total_cmp);
    l[..n].iter().sum::<f32>() / n as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::develop::{Edit, MIST_PROCESS, PRESENCE_PROCESS, process, tone, tone_with};
    use image::Rgb;

    fn misted(src: &RgbImage, mist: f32) -> RgbImage {
        let mut out = src.clone();
        tone(&mut out, &Edit { mist, ..Default::default() });
        out
    }

    fn luma8(p: &Rgb<u8>) -> f32 {
        LUM[0] * p[0] as f32 + LUM[1] * p[1] as f32 + LUM[2] * p[2] as f32
    }

    /// A dark club frame: a black room (code 3), a white flash-lit shirt, a small light, a skin-ish
    /// mid-grey textured face.
    fn club() -> RgbImage {
        RgbImage::from_fn(600, 400, |x, y| {
            let shirt = (180..300).contains(&x) && (200..380).contains(&y);
            let light = ((x as f32 - 480.0).powi(2) + (y as f32 - 80.0).powi(2)).sqrt() < 6.0;
            let face = ((x as f32 - 240.0) / 50.0).powi(2) + ((y as f32 - 120.0) / 65.0).powi(2) < 1.0;
            if light || shirt {
                Rgb([250, 250, 248])
            } else if face {
                let t = if (x / 2 + y / 3) % 2 == 0 { 14 } else { -14 };
                Rgb([(170 + t) as u8, (128 + t) as u8, (106 + t) as u8])
            } else {
                Rgb([3, 3, 3])
            }
        })
    }

    /// Mist 0 changes nothing, and neither does a process without Mist (3): Mist is process 4's, and
    /// an edit taking it up moves to process 4.
    #[test]
    fn mist_zero_is_the_identity_and_mist_is_process_four() {
        let src = club();
        assert_eq!(misted(&src, 0.0), src, "mist 0: the identity");
        let mut a = src.clone();
        apply(&mut a, 0.0, process(4));
        assert_eq!(a, src);
        let mut b = src.clone();
        tone_with(&mut b, &Edit { mist: 100.0, process: 3, ..Default::default() }, process(3));
        assert_eq!(b, src, "process 3 has no Mist");
        assert_ne!(misted(&src, 40.0), src, "process 4 has");
        assert_eq!(Edit { mist: 40.0, process: 1, ..Default::default() }.sanitize().process, MIST_PROCESS);
        assert_eq!(Edit { pop: 40.0, process: 1, ..Default::default() }.sanitize().process, PRESENCE_PROCESS, "Pop alone stays on 3");
        // Process 4 renders process 3's tools exactly as process 3 did.
        let e = Edit { exposure: 0.4, blacks: -30.0, pop: 35.0, sheen: 50.0, ..Default::default() };
        let (mut c, mut d) = (src.clone(), src.clone());
        tone_with(&mut c, &Edit { process: 3, ..e.clone() }, process(3));
        tone_with(&mut d, &Edit { process: 4, ..e }, process(4));
        assert_eq!(c, d);
        // History words; unset, it doesn't serialize.
        assert_eq!(crate::develop::history::describe(&Edit::default(), &Edit { mist: 40.0, ..Default::default() }), "Mist +40");
        assert!(!serde_json::to_string(&Edit::default()).unwrap().contains("mist"));
    }

    /// Black Pro-Mist, not white: at 100 the darkest 5% move under 1/255, and the black room away
    /// from the lights doesn't move at all.
    #[test]
    fn blacks_stay_deep() {
        let src = club();
        let out = misted(&src, 100.0);
        let (a, b) = (dark_mean(&src, 0.05), dark_mean(&out, 0.05));
        assert!((b - a).abs() <= 1.0, "darkest 5%: {a} → {b}");
        for (x, y) in [(20, 20), (580, 380), (40, 300)] {
            assert_eq!(out.get_pixel(x, y), src.get_pixel(x, y), "the room at {x},{y}");
        }
    }

    /// A bright point source gains a halo that falls off with distance (and the glow stays in the
    /// light's surroundings: a light's own pixels don't clip harder).
    #[test]
    fn a_point_source_blooms_and_the_halo_falls_off() {
        let src = club();
        let out = misted(&src, 100.0);
        let at = |d: u32| luma8(out.get_pixel(480 + d, 80)) - luma8(src.get_pixel(480 + d, 80));
        let ring: Vec<f32> = [8, 12, 20, 30, 45, 70].iter().map(|&d| at(d)).collect();
        assert!(ring[0] > 8.0, "a visible halo next to the light: {ring:?}");
        assert!(ring.windows(2).all(|w| w[0] >= w[1]) && ring[3] > 0.0, "falls off with distance: {ring:?}");
        assert!(ring[3] < ring[0] * 0.2 && ring[5] == 0.0, "and is gone well before the room's far side: {ring:?}");
        // Around the big white shirt too.
        assert!(luma8(out.get_pixel(170, 300)) > luma8(src.get_pixel(170, 300)) + 5.0);
    }

    /// Fine texture on mid-tones softens: the face's pixel-to-pixel variance drops.
    #[test]
    fn mid_grey_texture_softens() {
        let src = club();
        let sd = |img: &RgbImage| {
            let v: Vec<f32> = (100..140).flat_map(|y| (220..260).map(move |x| (x, y))).map(|(x, y)| luma8(img.get_pixel(x, y))).collect();
            let m = v.iter().sum::<f32>() / v.len() as f32;
            (v.iter().map(|a| (a - m).powi(2)).sum::<f32>() / v.len() as f32).sqrt()
        };
        let (a, b, c) = (sd(&src), sd(&misted(&src, 40.0)), sd(&misted(&src, 100.0)));
        assert!(b < a * 0.85 && c < a * 0.6 && c > a * 0.1, "texture sd {a} → {b} (40) → {c} (100)");
    }

    /// A saturated light glows in its own colour.
    #[test]
    fn a_coloured_light_glows_in_its_colour() {
        let src = RgbImage::from_fn(400, 300, |x, y| {
            if ((x as f32 - 200.0).powi(2) + (y as f32 - 150.0).powi(2)).sqrt() < 10.0 { Rgb([255, 40, 200]) } else { Rgb([2, 2, 2]) }
        });
        let out = misted(&src, 100.0);
        for d in [14, 20, 28] {
            let p = out.get_pixel(200 + d, 150);
            assert!(p[0] > 20 && p[0] > p[2] && p[2] as f32 > p[1] as f32 * 2.0, "magenta glow at {d}: {p:?}");
        }
    }

    /// Radii are shares of the long edge: a render at twice the size, scaled back, matches.
    #[test]
    fn mist_is_size_free() {
        let src = club();
        let big = image::imageops::resize(&src, 1200, 800, image::imageops::FilterType::Triangle);
        let small = image::imageops::resize(&big, 600, 400, image::imageops::FilterType::Triangle);
        let diff = |m: f32| {
            let a = image::imageops::resize(&misted(&big, m), 600, 400, image::imageops::FilterType::Triangle);
            let b = misted(&small, m);
            a.pixels().zip(b.pixels()).map(|(p, q)| (0..3).map(|k| (p[k] as f64 - q[k] as f64).abs()).sum::<f64>()).sum::<f64>()
                / (600.0 * 400.0 * 3.0)
        };
        let (plain, mist) = (diff(0.0), diff(100.0));
        assert!(mist < plain + 0.5, "size-free: {plain} without, {mist} with");
    }
}
