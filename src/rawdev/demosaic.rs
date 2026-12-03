//! The in-house route from a Bayer mosaic to scene-linear RGB (ADR 0023): black level, as-shot
//! white balance, then Malvar–He–Cutler gradient-corrected interpolation with each interpolated
//! value held inside its neighbours' range (no overshoot, so no halo: nothing here sharpens), then
//! gentle colour noise reduction (the chroma of a small neighbourhood; luminance is left alone).
//!
//! At half size ([`Mode::Half`], the "superpixel" develop) each 2×2 quad becomes one pixel with no
//! interpolation across colours: green is the mean of its two greens (whose centre is the quad's),
//! red and blue are moved the quarter of an output pixel from where their sample sits to the quad's
//! centre (bilinear over the neighbouring quads: 9/16, 3/16, 3/16, 1/16), so every channel lands on
//! the same point and the picture is exactly the full frame at half scale. [`Mode::Quads`] is the
//! plain mean of each quad, the copy the camera match is fitted on.
//!
//! Linear RGB that comes demosaiced ([`Mosaic::rgb`], Sony's M and S sizes) is only levelled:
//! full size as it is, half size and quads the plain mean of each 2×2 block (the frame at half
//! scale, every pixel on its block's centre).
//!
//! Rows are made on demand, in bands, so the whole frame never sits in memory as floats; each band
//! is spread over the cores.

use super::sensor::Mosaic;
use rayon::prelude::*;

/// What one output pixel is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// One pixel per sensor pixel: MHC demosaic.
    Full,
    /// One pixel per 2×2 quad, every channel moved to the quad's centre (the half-size develop).
    Half,
    /// One pixel per 2×2 quad, each colour the plain mean of its samples (the camera match's copy,
    /// area-averaged to 1024 px, where the quarter-pixel offsets are long gone).
    Quads,
}

/// White-balanced camera RGB, in rows.
pub struct Developer<'a> {
    m: &'a Mosaic,
    pub mode: Mode,
    /// Chroma noise reduction radius, in output pixels (0 = none).
    pub chroma: usize,
    pub width: u32,
    pub height: u32,
    gain: [[f32; 2]; 2],
    /// Linear RGB ([`Mosaic::rgb`]): each channel's white balance over the white above black.
    rgb_gain: [f32; 3],
    /// Half size: where red and blue sit in the quad (x, y), when the pattern is a Bayer one.
    bayer: Option<([usize; 2], [usize; 2])>,
}

/// Mirror a coordinate at the edges by two (keeps the CFA phase), as MHC reads past the frame.
#[inline]
fn mirror(v: isize, n: isize) -> usize {
    let mut v = v;
    if v < 0 {
        v += 2 * ((1 - v) / 2);
    }
    while v >= n {
        v -= 2;
    }
    v as usize
}

/// Columns of padding each side of a full-size band's plane (MHC reads two away).
const PAD: usize = 2;

impl<'a> Developer<'a> {
    /// `chroma` is the noise reduction radius at full size; half size uses half of it (rounded up),
    /// the same reach on the sensor.
    pub fn new(m: &'a Mosaic, mode: Mode, chroma: usize) -> Developer<'a> {
        let (w, h) = if mode == Mode::Full { (m.w, m.h) } else { (m.w / 2, m.h / 2) };
        let gain = [0, 1].map(|y| [0, 1].map(|x| m.wb[m.cfa[y][x] as usize] / (m.white - m.black[y][x]).max(1.0)));
        let rgb_gain = m.wb.map(|g| g / (m.white - m.black[0][0]).max(1.0));
        let chroma = match mode {
            Mode::Full => chroma,
            Mode::Half => chroma.div_ceil(2),
            Mode::Quads => 0,
        };
        let at = |c: u8| -> Vec<[usize; 2]> { (0..4).filter(|i| m.cfa[i / 2][i % 2] == c).map(|i| [i % 2, i / 2]).collect() };
        let (r, g, b) = (at(0), at(1), at(2));
        let bayer = (r.len() == 1 && g.len() == 2 && b.len() == 1).then(|| (r[0], b[0]));
        Developer { m, mode, chroma, width: w as u32, height: h as u32, gain, rgb_gain, bayer }
    }

    /// Crop pixel (x, y): black subtracted, scaled to 0…1 and white balanced. Clipped at 1 (the
    /// white-balanced sensor's white), so a clipped highlight stays neutral.
    #[inline]
    fn at(&self, x: usize, y: usize) -> f32 {
        let m = self.m;
        let v = m.data[(m.oy + y) * m.stride + m.ox + x] as f32;
        ((v - m.black[y & 1][x & 1]) * self.gain[y & 1][x & 1]).clamp(0.0, 1.0)
    }

    #[inline]
    fn colour(&self, x: usize, y: usize) -> usize {
        self.m.cfa[y & 1][x & 1] as usize
    }

    /// Rows `y0..y1` of the output as RGB floats, `width * 3` per row.
    pub fn rows(&self, y0: u32, y1: u32) -> Vec<f32> {
        let (y0, y1) = (y0 as usize, (y1 as usize).min(self.height as usize));
        let w = self.width as usize;
        if y0 >= y1 {
            return vec![];
        }
        // A band with a margin for the chroma blur, then blurred and trimmed.
        let r = self.chroma;
        let (b0, b1) = (y0.saturating_sub(r), (y1 + r).min(self.height as usize));
        let mut band = match (self.mode, self.bayer) {
            _ if self.m.rgb => self.rgb_band(b0, b1),
            (Mode::Full, _) => self.mhc_band(b0, b1),
            (Mode::Half, Some((rp, bp))) => self.half_band(b0, b1, rp, bp),
            _ => self.quads(b0, b1),
        };
        if r > 0 {
            chroma_blur(&mut band, w, b1 - b0, r);
        }
        band.drain(..(y0 - b0) * w * 3);
        band.truncate((y1 - y0) * w * 3);
        band
    }

    /// Linear RGB rows: each pixel levelled (full size), or each 2×2 block's mean.
    fn rgb_band(&self, y0: usize, y1: usize) -> Vec<f32> {
        let (m, w) = (self.m, self.width as usize);
        let k = if self.mode == Mode::Full { 1 } else { 2 };
        let at = |x: usize, y: usize, c: usize| {
            let v = m.data[((m.oy + y) * m.stride + m.ox + x) * 3 + c] as f32;
            ((v - m.black[0][0]) * self.rgb_gain[c]).clamp(0.0, 1.0)
        };
        let mut out = vec![0f32; (y1 - y0) * w * 3];
        out.par_chunks_mut(w * 3).enumerate().for_each(|(j, row)| {
            let y = k * (y0 + j);
            for (x, px) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                *px = [0, 1, 2].map(|c| {
                    let mut s = 0.0;
                    for dy in 0..k {
                        for dx in 0..k {
                            s += at(k * x + dx, y + dy, c);
                        }
                    }
                    s / (k * k) as f32
                });
            }
        });
        out
    }

    /// Each quad's colours averaged where they sit.
    fn quads(&self, y0: usize, y1: usize) -> Vec<f32> {
        let w = self.width as usize;
        let mut out = vec![0f32; (y1 - y0) * w * 3];
        out.par_chunks_mut(w * 3).enumerate().for_each(|(j, row)| {
            let y = 2 * (y0 + j);
            for (x, px) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let mut acc = [0f32; 3];
                let mut n = [0f32; 3];
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let c = self.colour(2 * x + dx, y + dy);
                    acc[c] += self.at(2 * x + dx, y + dy);
                    n[c] += 1.0;
                }
                *px = [0, 1, 2].map(|c| if n[c] > 0.0 { acc[c] / n[c] } else { 0.0 });
            }
        });
        out
    }

    /// The superpixel develop: green the mean of the quad's two greens; red and blue each from its
    /// own quad and the neighbours on the far side of the quad's centre, so it lands there too.
    fn half_band(&self, y0: usize, y1: usize, rp: [usize; 2], bp: [usize; 2]) -> Vec<f32> {
        let (w, h) = (self.width as usize, self.height as usize);
        let greens: Vec<[usize; 2]> = (0..4).map(|i| [i % 2, i / 2]).filter(|&p| p != rp && p != bp).collect();
        let (g0, g1) = (greens[0], greens[1]);
        // A sample at offset 0 of its quad sits left of (above) the centre: the other quad is the next one.
        let step = |o: usize, q: usize, n: usize| if o == 0 { (q + 1).min(n - 1) } else { q.saturating_sub(1) };
        let mut out = vec![0f32; (y1 - y0) * w * 3];
        out.par_chunks_mut(w * 3).enumerate().for_each(|(j, row)| {
            let qy = y0 + j;
            let (ry, by) = (step(rp[1], qy, h), step(bp[1], qy, h));
            for (qx, px) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let s = |p: [usize; 2], qx: usize, qy: usize| self.at(2 * qx + p[0], 2 * qy + p[1]);
                let moved = |p: [usize; 2], ny: usize| {
                    let nx = step(p[0], qx, w);
                    0.5625 * s(p, qx, qy) + 0.1875 * (s(p, nx, qy) + s(p, qx, ny)) + 0.0625 * s(p, nx, ny)
                };
                *px = [moved(rp, ry), 0.5 * (s(g0, qx, qy) + s(g1, qx, qy)), moved(bp, by)];
            }
        });
        out
    }

    /// Full-size rows `y0..y1` by MHC. The band's samples (black, gain and clip applied, mirrored
    /// past the frame's edges as MHC reads them) are laid out once in a padded plane, so each
    /// pixel reads its 21 neighbours straight from it: the same values, in the same order, as
    /// reading the mosaic per tap.
    fn mhc_band(&self, y0: usize, y1: usize) -> Vec<f32> {
        let (mw, mh) = (self.m.w as isize, self.m.h as isize);
        let w = self.width as usize;
        let pw = w + 2 * PAD;
        let ph = y1 - y0 + 2 * PAD;
        let mut plane = vec![0f32; pw * ph];
        plane.par_chunks_mut(pw).enumerate().for_each(|(j, row)| {
            let y = mirror(y0 as isize + j as isize - PAD as isize, mh);
            for (i, v) in row.iter_mut().enumerate() {
                *v = self.at(mirror(i as isize - PAD as isize, mw), y);
            }
        });
        let mut out = vec![0f32; (y1 - y0) * w * 3];
        out.par_chunks_mut(w * 3).enumerate().for_each(|(j, row)| {
            let y = y0 + j;
            let base = (j + PAD) * pw + PAD;
            for (x, px) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                *px = self.mhc(&plane, base + x, pw, x, y);
            }
        });
        out
    }

    /// Malvar–He–Cutler at (x, y), whose sample is `plane[i]` (rows `pw` apart), each interpolated
    /// channel clamped to the range of the samples of that colour around it.
    #[inline(always)]
    fn mhc(&self, plane: &[f32], i: usize, pw: usize, x: usize, y: usize) -> [f32; 3] {
        let p = |dx: isize, dy: isize| plane[(i as isize + dy * pw as isize + dx) as usize];
        let own = self.colour(x, y);
        let c0 = p(0, 0);
        let mut out = [0f32; 3];
        out[own] = c0;
        let axial = p(-2, 0) + p(2, 0) + p(0, -2) + p(0, 2);
        let n4 = [p(-1, 0), p(1, 0), p(0, -1), p(0, 1)];
        let d4 = [p(-1, -1), p(1, -1), p(-1, 1), p(1, 1)];
        let range = |v: &[f32]| v.iter().fold((f32::MAX, f32::MIN), |(a, b), &x| (a.min(x), b.max(x)));
        let held = |v: f32, s: &[f32]| {
            let (lo, hi) = range(s);
            v.clamp(lo, hi)
        };
        if own == 1 {
            // Green site: red and blue from the row or the column, by where they are.
            let row_colour = self.colour(x + 1, y);
            let col_colour = self.colour(x, y + 1);
            let diag = d4.iter().sum::<f32>();
            let (h2, v2) = (p(-2, 0) + p(2, 0), p(0, -2) + p(0, 2));
            // Neighbours in the row (W, E).
            let in_row = (5.0 * c0 + 4.0 * (n4[0] + n4[1]) - diag - h2 + 0.5 * v2) / 8.0;
            let in_col = (5.0 * c0 + 4.0 * (n4[2] + n4[3]) - diag - v2 + 0.5 * h2) / 8.0;
            out[row_colour] = held(in_row, &n4[..2]);
            out[col_colour] = held(in_col, &n4[2..]);
        } else {
            let other = 2 - own;
            let g = (4.0 * c0 + 2.0 * n4.iter().sum::<f32>() - axial) / 8.0;
            let o = (6.0 * c0 + 2.0 * d4.iter().sum::<f32>() - 1.5 * axial) / 8.0;
            out[1] = held(g, &n4);
            out[other] = held(o, &d4);
        }
        out
    }
}

/// Columns per task of the blur's vertical pass.
const STRIP: usize = 256;

/// Colour noise reduction: the colour differences (R − G, B − G) averaged over a (2r+1)² box,
/// green (most of luminance) kept as it is. Rows, then columns, each a running sum (edges clamped);
/// the columns are done a strip at a time, row by row, so memory is read in order.
fn chroma_blur(band: &mut [f32], w: usize, h: usize, r: usize) {
    let n = (2 * r + 1) as f32;
    // Rows: the colour differences, blurred along the row.
    let mut d = vec![[0f32; 2]; w * h];
    d.par_chunks_mut(w).zip(band.par_chunks(w * 3)).for_each(|(out, px)| {
        let diff: Vec<[f32; 2]> = px.as_chunks::<3>().0.iter().map(|p| [p[0] - p[1], p[2] - p[1]]).collect();
        let at = |i: isize| diff[i.clamp(0, w as isize - 1) as usize];
        let mut acc = [0f32; 2];
        for i in -(r as isize)..=(r as isize) {
            let v = at(i);
            acc[0] += v[0];
            acc[1] += v[1];
        }
        for (i, o) in out.iter_mut().enumerate() {
            *o = [acc[0] / n, acc[1] / n];
            let (a, b) = (at(i as isize + r as isize + 1), at(i as isize - r as isize));
            acc[0] += a[0] - b[0];
            acc[1] += a[1] - b[1];
        }
    });
    // Columns, a strip of columns per task.
    let strips: Vec<(usize, Vec<[f32; 2]>)> = (0..w.div_ceil(STRIP))
        .into_par_iter()
        .map(|s| {
            let (c0, c1) = (s * STRIP, ((s + 1) * STRIP).min(w));
            let sw = c1 - c0;
            let row = |y: isize| &d[y.clamp(0, h as isize - 1) as usize * w + c0..][..sw];
            let mut acc = vec![[0f32; 2]; sw];
            for y in -(r as isize)..=(r as isize) {
                for (a, v) in acc.iter_mut().zip(row(y)) {
                    a[0] += v[0];
                    a[1] += v[1];
                }
            }
            let mut out = vec![[0f32; 2]; sw * h];
            for (y, o) in out.chunks_exact_mut(sw).enumerate() {
                let (add, sub) = (row(y as isize + r as isize + 1), row(y as isize - r as isize));
                for (((o, a), p), q) in o.iter_mut().zip(acc.iter_mut()).zip(add).zip(sub) {
                    *o = [a[0] / n, a[1] / n];
                    a[0] += p[0] - q[0];
                    a[1] += p[1] - q[1];
                }
            }
            (c0, out)
        })
        .collect();
    band.par_chunks_mut(w * 3).enumerate().for_each(|(y, px)| {
        for (c0, s) in &strips {
            let sw = s.len() / h;
            for (p, c) in px[c0 * 3..(c0 + sw) * 3].as_chunks_mut::<3>().0.iter_mut().zip(&s[y * sw..(y + 1) * sw]) {
                p[0] = (p[1] + c[0]).max(0.0);
                p[2] = (p[1] + c[1]).max(0.0);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mosaic_cfa(w: usize, h: usize, cfa: [[u8; 2]; 2], f: impl Fn(usize, usize) -> [f32; 3]) -> Mosaic {
        let data = (0..h)
            .flat_map(|y| (0..w).map(move |x| (y, x)))
            .map(|(y, x)| (f(x, y)[cfa[y & 1][x & 1] as usize] * 15000.0) as u16 + 512)
            .collect();
        Mosaic { data, stride: w, ox: 0, oy: 0, w, h, black: [[512.0; 2]; 2], white: 15512.0, cfa, wb: [1.0, 1.0, 1.0], rgb: false }
    }

    fn mosaic(w: usize, h: usize, f: impl Fn(usize, usize) -> [f32; 3]) -> Mosaic {
        mosaic_cfa(w, h, [[0u8, 1], [1, 2]], f)
    }

    /// A flat colour comes back as that colour everywhere, at full and half size.
    #[test]
    fn a_flat_colour_survives() {
        let m = mosaic(64, 48, |_, _| [0.6, 0.3, 0.1]);
        for mode in [Mode::Full, Mode::Half, Mode::Quads] {
            let d = Developer::new(&m, mode, 2);
            let rows = d.rows(0, d.height);
            for p in rows.as_chunks::<3>().0 {
                for (c, want) in [0.6, 0.3, 0.1].iter().enumerate() {
                    assert!((p[c] - want).abs() < 2e-3, "{mode:?}: {p:?}");
                }
            }
        }
    }

    /// A hard edge has no overshoot either side (no halo), and a band of rows (with colour noise
    /// reduction) equals the same rows of the whole frame, at full and half size.
    #[test]
    fn an_edge_has_no_halo_and_bands_join() {
        let m = mosaic(64, 48, |x, _| if x < 31 { [0.1; 3] } else { [0.8; 3] });
        for v in Developer::new(&m, Mode::Full, 0).rows(0, 48) {
            assert!((0.1 - 1e-3..=0.8 + 1e-3).contains(&v), "{v}");
        }
        for mode in [Mode::Full, Mode::Half] {
            let d = Developer::new(&m, mode, 3);
            let w = d.width as usize;
            let all = d.rows(0, d.height);
            let band = d.rows(5, 12);
            assert_eq!(&all[5 * w * 3..12 * w * 3], &band[..], "{mode:?}");
        }
    }

    /// The superpixel develop puts every channel at the quad's centre: a ramp in x (the same in each
    /// colour) comes back with the three channels equal, whichever corner red and blue sit in, and
    /// at the value the ramp has at the quad's centre.
    #[test]
    fn half_size_channels_share_the_quads_centre() {
        let ramp = |x: usize, y: usize| {
            let v = 0.1 + 0.004 * (x as f32 + 0.5) + 0.002 * (y as f32 + 0.5);
            [v, v, v]
        };
        for cfa in [[[0u8, 1], [1, 2]], [[1, 0], [2, 1]], [[1, 2], [0, 1]], [[2, 1], [1, 0]]] {
            let m = mosaic_cfa(64, 48, cfa, ramp);
            let d = Developer::new(&m, Mode::Half, 0);
            let rows = d.rows(0, d.height);
            let w = d.width as usize;
            for qy in 1..d.height as usize - 1 {
                for qx in 1..w - 1 {
                    let p = &rows[(qy * w + qx) * 3..][..3];
                    let want = 0.1 + 0.004 * (2 * qx + 1) as f32 + 0.002 * (2 * qy + 1) as f32;
                    for (c, v) in p.iter().enumerate() {
                        // 16-bit quantisation of the mosaic: a few 1e-5.
                        assert!((v - want).abs() < 2e-4, "{cfa:?} ({qx}, {qy}) channel {c}: {v} vs {want}");
                    }
                }
            }
        }
    }

    /// Linear RGB (Sony's M / S sizes) isn't demosaiced: full size is each pixel levelled and white
    /// balanced, half size and quads each 2×2 block's mean (the frame at half scale), a crop's
    /// origin honoured.
    #[test]
    fn linear_rgb_is_levelled_not_demosaiced() {
        let (sw, sh, ox, oy, w, h) = (40, 30, 3, 2, 32, 24);
        let f = |x: usize, y: usize| [x as f32 / sw as f32, y as f32 / sh as f32, ((x * 7 + y * 3) % 11) as f32 / 11.0];
        let (black, white, wb) = (1024.0, 16895.0, [1.0, 1.0, 1.0]);
        let data: Vec<u16> =
            (0..sh).flat_map(|y| (0..sw).flat_map(move |x| f(x, y).map(|v| (black + v * (white - black)).round() as u16))).collect();
        let m = Mosaic { data, stride: sw, ox, oy, w, h, black: [[black; 2]; 2], white, cfa: [[0, 1], [1, 2]], wb, rgb: true };
        let lev = |x: usize, y: usize| f(ox + x, oy + y).map(|v| ((black + v * (white - black)).round() - black) / (white - black));
        let full = Developer::new(&m, Mode::Full, 0);
        assert_eq!((full.width, full.height), (w as u32, h as u32));
        let rows = full.rows(0, h as u32);
        for y in 0..h {
            for x in 0..w {
                let got = &rows[(y * w + x) * 3..][..3];
                let want = lev(x, y);
                assert!((0..3).all(|c| (got[c] - want[c]).abs() < 1e-6), "({x}, {y}): {got:?} vs {want:?}");
            }
        }
        for mode in [Mode::Half, Mode::Quads] {
            let half = Developer::new(&m, mode, 0);
            assert_eq!((half.width, half.height), (w as u32 / 2, h as u32 / 2));
            let rows = half.rows(0, half.height);
            for y in 0..h / 2 {
                for x in 0..w / 2 {
                    let got = &rows[(y * w / 2 + x) * 3..][..3];
                    let want = [0, 1, 2].map(|c| {
                        (lev(2 * x, 2 * y)[c] + lev(2 * x + 1, 2 * y)[c] + lev(2 * x, 2 * y + 1)[c] + lev(2 * x + 1, 2 * y + 1)[c]) / 4.0
                    });
                    assert!((0..3).all(|c| (got[c] - want[c]).abs() < 1e-6), "{mode:?} ({x}, {y}): {got:?} vs {want:?}");
                }
            }
        }
    }
}
