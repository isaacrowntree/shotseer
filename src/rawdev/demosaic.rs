//! The in-house route from a Bayer mosaic to scene-linear RGB (ADR 0023): black level, as-shot
//! white balance, then Malvar–He–Cutler gradient-corrected interpolation with each interpolated
//! value held inside its neighbours' range (no overshoot, so no halo: nothing here sharpens), then
//! gentle colour noise reduction (the chroma of a small neighbourhood; luminance is left alone).
//! A picture of half the sensor's size or less is made from whole 2×2 quads instead (no
//! interpolation at all). Rows are made on demand, so the whole frame never sits in memory as floats.

use super::arw::Mosaic;

/// White-balanced camera RGB, in rows.
pub struct Developer<'a> {
    m: &'a Mosaic,
    /// Half size: one pixel per 2×2 quad.
    pub half: bool,
    /// Chroma noise reduction radius at full size (0 = none).
    pub chroma: usize,
    pub width: u32,
    pub height: u32,
    gain: [[f32; 2]; 2],
}

impl<'a> Developer<'a> {
    pub fn new(m: &'a Mosaic, half: bool, chroma: usize) -> Developer<'a> {
        let (w, h) = if half { (m.w / 2, m.h / 2) } else { (m.w, m.h) };
        let gain = [0, 1].map(|y| [0, 1].map(|x| m.wb[m.cfa[y][x] as usize] / (m.white - m.black[y][x]).max(1.0)));
        Developer { m, half, chroma, width: w as u32, height: h as u32, gain }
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
        use rayon::prelude::*;
        let (y0, y1) = (y0 as usize, (y1 as usize).min(self.height as usize));
        let w = self.width as usize;
        if self.half {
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
            return out;
        }
        // Full size: demosaic a band with a margin for the chroma blur, then blur and trim.
        let r = self.chroma;
        let (b0, b1) = (y0.saturating_sub(r), (y1 + r).min(self.height as usize));
        let mut band = vec![0f32; (b1 - b0) * w * 3];
        band.par_chunks_mut(w * 3).enumerate().for_each(|(j, row)| {
            for (x, px) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                *px = self.mhc(x, b0 + j);
            }
        });
        if r > 0 {
            chroma_blur(&mut band, w, b1 - b0, r);
        }
        band.drain(..(y0 - b0) * w * 3);
        band.truncate((y1 - y0) * w * 3);
        band
    }

    /// Malvar–He–Cutler at (x, y), each interpolated channel clamped to the range of the samples
    /// of that colour around it.
    #[inline]
    fn mhc(&self, x: usize, y: usize) -> [f32; 3] {
        let (w, h) = (self.m.w as isize, self.m.h as isize);
        let p = |dx: isize, dy: isize| {
            let (mut xx, mut yy) = (x as isize + dx, y as isize + dy);
            // Mirror at the edges by two (keeps the CFA phase).
            if xx < 0 {
                xx += 2 * ((1 - xx) / 2);
            }
            if yy < 0 {
                yy += 2 * ((1 - yy) / 2);
            }
            while xx >= w {
                xx -= 2;
            }
            while yy >= h {
                yy -= 2;
            }
            self.at(xx as usize, yy as usize)
        };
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

/// Colour noise reduction: the colour differences (R − G, B − G) averaged over a (2r+1)² box,
/// green (most of luminance) kept as it is.
fn chroma_blur(band: &mut [f32], w: usize, h: usize, r: usize) {
    let mut d: Vec<[f32; 2]> = band.as_chunks::<3>().0.iter().map(|p| [p[0] - p[1], p[2] - p[1]]).collect();
    let blur = |src: &[[f32; 2]], stride_x: usize, len: usize, count: usize, step: usize| -> Vec<[f32; 2]> {
        let mut out = vec![[0f32; 2]; src.len()];
        for line in 0..count {
            let base = line * step;
            let mut acc = [0f32; 2];
            let at = |i: isize| src[base + (i.clamp(0, len as isize - 1) as usize) * stride_x];
            for i in -(r as isize)..=(r as isize) {
                let v = at(i);
                acc[0] += v[0];
                acc[1] += v[1];
            }
            let n = (2 * r + 1) as f32;
            for i in 0..len {
                out[base + i * stride_x] = [acc[0] / n, acc[1] / n];
                let (a, b) = (at(i as isize + r as isize + 1), at(i as isize - r as isize));
                acc[0] += a[0] - b[0];
                acc[1] += a[1] - b[1];
            }
        }
        out
    };
    d = blur(&d, 1, w, h, w); // rows
    d = blur(&d, w, h, w, 1); // columns
    for (p, c) in band.as_chunks_mut::<3>().0.iter_mut().zip(&d) {
        p[0] = (p[1] + c[0]).max(0.0);
        p[2] = (p[1] + c[1]).max(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mosaic(w: usize, h: usize, f: impl Fn(usize, usize) -> [f32; 3]) -> Mosaic {
        let cfa = [[0u8, 1], [1, 2]];
        let data = (0..h)
            .flat_map(|y| (0..w).map(move |x| (y, x)))
            .map(|(y, x)| (f(x, y)[cfa[y & 1][x & 1] as usize] * 15000.0) as u16 + 512)
            .collect();
        Mosaic { data, stride: w, ox: 0, oy: 0, w, h, black: [[512.0; 2]; 2], white: 15512.0, cfa, wb: [1.0, 1.0, 1.0] }
    }

    /// A flat colour comes back as that colour everywhere, at full and half size.
    #[test]
    fn a_flat_colour_survives() {
        let m = mosaic(64, 48, |_, _| [0.6, 0.3, 0.1]);
        for half in [false, true] {
            let d = Developer::new(&m, half, 2);
            let rows = d.rows(0, d.height);
            for p in rows.as_chunks::<3>().0 {
                for (c, want) in [0.6, 0.3, 0.1].iter().enumerate() {
                    assert!((p[c] - want).abs() < 2e-3, "half {half}: {p:?}");
                }
            }
        }
    }

    /// A hard edge has no overshoot either side (no halo), and a band of rows (with colour noise
    /// reduction) equals the same rows of the whole frame.
    #[test]
    fn an_edge_has_no_halo_and_bands_join() {
        let m = mosaic(64, 48, |x, _| if x < 31 { [0.1; 3] } else { [0.8; 3] });
        for v in Developer::new(&m, false, 0).rows(0, 48) {
            assert!((0.1 - 1e-3..=0.8 + 1e-3).contains(&v), "{v}");
        }
        let d = Developer::new(&m, false, 2);
        let all = d.rows(0, d.height);
        let band = d.rows(10, 20);
        assert_eq!(&all[10 * 64 * 3..20 * 64 * 3], &band[..]);
    }
}
