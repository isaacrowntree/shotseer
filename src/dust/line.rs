//! Hairs and fibres: long thin dust a round profile can't describe. In the narrow-aperture stack
//! they are elongated dark components; each is kept as a polyline (sensor pixels of the stack)
//! and measured per photo as a chain of overlapping round dabs along it, all at one width, whose
//! depths are solved together (least squares, non-negative). Removing it is then the same
//! division as for specks (one `Spot` per dab), so both renderers handle it unchanged.

use super::{Plane, Prep, Stack, masked_gauss, profile, solve6};

/// A hair found in the stack: its centre line, in the stack's pixels.
#[derive(Debug, Clone)]
pub(super) struct LineCand {
    pub pts: Vec<(f32, f32)>,
}

impl LineCand {
    pub fn centre(&self) -> (f32, f32) {
        let n = self.pts.len().max(1) as f32;
        (self.pts.iter().map(|p| p.0).sum::<f32>() / n, self.pts.iter().map(|p| p.1).sum::<f32>() / n)
    }
    /// Distance from (x, y) to the polyline.
    pub fn dist(&self, x: f32, y: f32) -> f32 {
        dist_to(&self.pts, x, y)
    }
}

fn dist_to(pts: &[(f32, f32)], x: f32, y: f32) -> f32 {
    if pts.len() == 1 {
        return (x - pts[0].0).hypot(y - pts[0].1);
    }
    pts.windows(2)
        .map(|s| {
            let (ax, ay, bx, by) = (s[0].0, s[0].1, s[1].0, s[1].1);
            let (dx, dy) = (bx - ax, by - ay);
            let l2 = (dx * dx + dy * dy).max(1e-6);
            let t = (((x - ax) * dx + (y - ay) * dy) / l2).clamp(0.0, 1.0);
            (x - ax - t * dx).hypot(y - ay - t * dy)
        })
        .fold(f32::MAX, f32::min)
}

/// Points every `step` along a polyline.
pub(super) fn resample(pts: &[(f32, f32)], step: f32) -> Vec<(f32, f32)> {
    let mut out = vec![pts[0]];
    let mut carry = 0.0;
    for s in pts.windows(2) {
        let (ax, ay, bx, by) = (s[0].0, s[0].1, s[1].0, s[1].1);
        let len = (bx - ax).hypot(by - ay);
        let mut t = step - carry;
        while t <= len {
            out.push((ax + (bx - ax) * t / len, ay + (by - ay) * t / len));
            t += step;
        }
        carry = len - (t - step);
    }
    if let Some(&l) = pts.last()
        && out.last().is_some_and(|o| (o.0 - l.0).hypot(o.1 - l.1) > 0.3 * step)
    {
        out.push(l);
    }
    out
}

impl Stack {
    /// Elongated dark components of the stack (hairs): at least 14 px long, 3× as long as wide.
    pub(super) fn lines(&self, min_n: u16) -> Vec<LineCand> {
        let (w, h) = (self.w, self.h);
        let valid: Vec<bool> = self.n.iter().map(|&n| n >= min_n).collect();
        let mut mean = Plane::new(w, h);
        let mut se = Plane::new(w, h);
        for i in 0..w * h {
            if valid[i] {
                let n = self.n[i] as f32;
                let m = self.sum[i] / n;
                mean.d[i] = m;
                se.d[i] = ((self.sq[i] / n - m * m).max(0.004 * 0.004) / n).sqrt();
            }
        }
        let (a, cov) = masked_gauss(&mean, &valid, 1.5);
        let (b, _) = masked_gauss(&mean, &valid, 8.0);
        let (e, _) = masked_gauss(&se, &valid, 1.5);
        let q: Vec<f32> = (0..w * h).map(|i| if valid[i] && cov.d[i] > 0.5 { (a.d[i] - b.d[i]) / (e.d[i] + 1e-4) } else { 0.0 }).collect();
        let mut v: Vec<f32> = q.iter().zip(&valid).filter(|(_, ok)| **ok).map(|(x, _)| x.abs()).step_by(7).collect();
        if v.len() < 100 {
            return vec![];
        }
        let k = v.len() / 2;
        let mad = *v.select_nth_unstable_by(k, |a, b| a.total_cmp(b)).1 * 1.4826;
        let thr = -5.0 * mad.max(0.05);
        let mut mask: Vec<bool> = (0..w * h).map(|i| q[i] < thr && a.d[i] - b.d[i] < -0.004).collect();
        let mut out = vec![];
        for start in 0..w * h {
            if !mask[start] {
                continue;
            }
            // One component (8-connected).
            let mut comp = vec![start];
            mask[start] = false;
            let mut j = 0;
            while j < comp.len() && comp.len() < 20_000 {
                let (x, y) = ((comp[j] % w) as isize, (comp[j] / w) as isize);
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let (nx, ny) = (x + dx, y + dy);
                        if nx >= 0 && ny >= 0 && (nx as usize) < w && (ny as usize) < h {
                            let n = ny as usize * w + nx as usize;
                            if mask[n] {
                                mask[n] = false;
                                comp.push(n);
                            }
                        }
                    }
                }
                j += 1;
            }
            if comp.len() < 12 {
                continue;
            }
            // Along the edge of what the stack can see (a horizon, the border of a smooth area)
            // the background is extrapolated: dark lines there are that, not hairs.
            let at_edge = comp
                .iter()
                .filter(|&&i| {
                    let (x, y) = ((i % w) as isize, (i / w) as isize);
                    (-2..=2).any(|dy| {
                        (-2..=2).any(|dx| {
                            let (nx, ny) = (x + dx, y + dy);
                            nx < 0 || ny < 0 || nx as usize >= w || ny as usize >= h || !valid[ny as usize * w + nx as usize]
                        })
                    })
                })
                .count();
            if at_edge * 10 > comp.len() * 3 {
                continue;
            }
            // Shape: principal axes.
            let n = comp.len() as f32;
            let (mx, my) = (comp.iter().map(|&i| (i % w) as f32).sum::<f32>() / n, comp.iter().map(|&i| (i / w) as f32).sum::<f32>() / n);
            let (mut sxx, mut syy, mut sxy) = (0f32, 0f32, 0f32);
            for &i in &comp {
                let (dx, dy) = ((i % w) as f32 - mx, (i / w) as f32 - my);
                sxx += dx * dx;
                syy += dy * dy;
                sxy += dx * dy;
            }
            let (sxx, syy, sxy) = (sxx / n, syy / n, sxy / n);
            let tr = sxx + syy;
            let det = sxx * syy - sxy * sxy;
            let disc = (tr * tr / 4.0 - det).max(0.0).sqrt();
            let (l1, l2) = (tr / 2.0 + disc, (tr / 2.0 - disc).max(0.05));
            let length = (12.0 * l1).sqrt(); // a uniform segment of length L has variance L²/12
            if length < 14.0 || l1 / l2 < 9.0 {
                continue;
            }
            let ang = 0.5 * (2.0 * sxy).atan2(sxx - syy);
            let (ux, uy) = (ang.cos(), ang.sin());
            // Centre line: mean across the component in 2 px bins along its axis.
            let proj: Vec<(f32, f32, f32)> = comp
                .iter()
                .map(|&i| {
                    let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
                    ((x - mx) * ux + (y - my) * uy, x, y)
                })
                .collect();
            let lo = proj.iter().map(|p| p.0).fold(f32::MAX, f32::min);
            let hi = proj.iter().map(|p| p.0).fold(f32::MIN, f32::max);
            let bins = (((hi - lo) / 2.0).ceil() as usize).max(1);
            let mut acc = vec![(0f32, 0f32, 0f32); bins];
            for &(t, x, y) in &proj {
                let b = (((t - lo) / 2.0) as usize).min(bins - 1);
                acc[b].0 += x;
                acc[b].1 += y;
                acc[b].2 += 1.0;
            }
            let pts: Vec<(f32, f32)> = acc.iter().filter(|a| a.2 > 0.0).map(|a| (a.0 / a.2, a.1 / a.2)).collect();
            // A hair is dark (≥ 1.5 % on average along it, as clear as a speck must be); faint
            // streaks along a stack's seams are not.
            let md = comp.iter().map(|&i| a.d[i] - b.d[i]).sum::<f32>() / n;
            let mq = comp.iter().map(|&i| q[i]).sum::<f32>() / n / mad.max(0.05);
            if std::env::var_os("SHOTSEER_DUST_DEBUG").is_some() {
                eprintln!("dust line: at {mx:.0},{my:.0} length {length:.0} px, {} px, mean depth {md:.4}, mean q {mq:.1}", comp.len());
            }
            if pts.len() >= 3 && md < -0.015 && mq < -8.0 {
                out.push(LineCand { pts });
            }
        }
        out
    }
}

/// A hair as one photo shows it (pixels of that prep): its dabs, their common radius, their
/// log depths, and how clearly it shows.
#[derive(Debug, Clone)]
pub(super) struct LineFit {
    pub dabs: Vec<(f32, f32)>,
    pub r: f32,
    pub a: Vec<f32>,
    pub snr: f32,
}

impl LineFit {
    /// Median share of light taken along it.
    pub fn depth(&self) -> f32 {
        let mut v: Vec<f32> = self.a.clone();
        v.sort_by(f32::total_cmp);
        1.0 - (-v[v.len() / 2]).exp()
    }
}

/// Measure a hair along `pts` (this prep's pixels): for each candidate width, dabs every radius
/// along it, background a quadratic over the smooth ring 3–5 radii from the line, depths by
/// non-negative least squares; the width with the least error wins. None where the area isn't
/// smooth enough to tell.
pub(super) fn fit_line(p: &Prep, pts: &[(f32, f32)]) -> Option<LineFit> {
    // Every pixel within reach of the widest width: its distance to the line and its position
    // along it (arc length), computed once for all widths.
    const WIDEST: f32 = 4.8;
    let reach = 5.0 * WIDEST + 1.0;
    let x0 = (pts.iter().map(|d| d.0).fold(f32::MAX, f32::min) - reach).floor().max(0.0) as usize;
    let y0 = (pts.iter().map(|d| d.1).fold(f32::MAX, f32::min) - reach).floor().max(0.0) as usize;
    let x1 = ((pts.iter().map(|d| d.0).fold(f32::MIN, f32::max) + reach).ceil().max(0.0) as usize).min(p.w.saturating_sub(1));
    let y1 = ((pts.iter().map(|d| d.1).fold(f32::MIN, f32::max) + reach).ceil().max(0.0) as usize).min(p.h.saturating_sub(1));
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let seg_start: Vec<f32> = std::iter::once(0.0)
        .chain(pts.windows(2).scan(0.0, |acc, s| {
            *acc += (s[1].0 - s[0].0).hypot(s[1].1 - s[0].1);
            Some(*acc)
        }))
        .collect();
    let mut px: Vec<(f32, f32, f32, f32, usize)> = vec![]; // x, y, distance, arc length, index
    for y in y0..=y1 {
        for x in x0..=x1 {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let (mut best_d, mut best_t) = (f32::MAX, 0.0);
            for (k, s) in pts.windows(2).enumerate() {
                let (ax, ay, bx, by) = (s[0].0, s[0].1, s[1].0, s[1].1);
                let (dx, dy) = (bx - ax, by - ay);
                let l2 = (dx * dx + dy * dy).max(1e-6);
                let t = (((fx - ax) * dx + (fy - ay) * dy) / l2).clamp(0.0, 1.0);
                let d = (fx - ax - t * dx).hypot(fy - ay - t * dy);
                if d < best_d {
                    (best_d, best_t) = (d, seg_start[k] + t * l2.sqrt());
                }
            }
            if best_d < reach {
                px.push((fx, fy, best_d, best_t, y * p.w + x));
            }
        }
    }
    let mut best: Option<(f32, LineFit)> = None;
    for r in [0.8f32, 1.2, 1.7, 2.4, 3.4, WIDEST] {
        let dabs = resample(pts, r);
        let (cx, cy) = ((x0 + x1) as f32 / 2.0, (y0 + y1) as f32 / 2.0);
        // Dab k sits at arc length k·r (resample's spacing).
        let win = ((x1 - x0).max(y1 - y0) as f32 / 2.0).max(1.0);
        let basis = |x: f32, y: f32| {
            let (u, v) = ((x - cx) / win, (y - cy) / win);
            [1.0, u, v, u * u, v * v, u * v]
        };
        let (mut ring, mut core, mut core_t, mut ring_all, mut core_all) = (vec![], vec![], vec![], 0usize, 0usize);
        for &(fx, fy, d, t, i) in &px {
            if d < 2.5 * r {
                core_all += 1;
                if p.smooth[i] {
                    core.push((fx, fy, p.logy.d[i]));
                    core_t.push(t);
                }
            } else if (3.0 * r..5.0 * r).contains(&d) {
                ring_all += 1;
                if p.smooth[i] {
                    ring.push((fx, fy, p.logy.d[i]));
                }
            }
        }
        if ring.len() < 30 || ring.len() * 2 < ring_all || (core.len() as f32) < 0.7 * core_all as f32 {
            continue;
        }
        let (mut ata, mut atb) = ([[0f64; 6]; 6], [0f64; 6]);
        for q in &ring {
            let b = basis(q.0, q.1);
            for i in 0..6 {
                atb[i] += (b[i] * q.2) as f64;
                for j in 0..6 {
                    ata[i][j] += (b[i] * b[j]) as f64;
                }
            }
        }
        let Some(co) = solve6(ata, atb) else { continue };
        let bg = |x: f32, y: f32| basis(x, y).iter().zip(&co).map(|(b, c)| *b as f64 * c).sum::<f64>() as f32;
        let noise = (ring.iter().map(|q| (q.2 - bg(q.0, q.1)).powi(2)).sum::<f32>() / ring.len() as f32).sqrt().max(1e-3);
        let e: Vec<f32> = core.iter().map(|q| q.2 - bg(q.0, q.1)).collect();
        // Profiles of each dab at each core pixel (dabs further than 3 radii: none).
        let n = dabs.len();
        let pr: Vec<Vec<(usize, f32)>> = core
            .iter()
            .zip(&core_t)
            .map(|(q, t)| {
                // Only the dabs within 3 radii along the line can reach this pixel.
                let lo = ((t / r) - 3.5).floor().max(0.0) as usize;
                let hi = (((t / r) + 3.5).ceil() as usize).min(n.saturating_sub(1));
                (lo..=hi)
                    .filter_map(|k| {
                        let d = dabs[k];
                        let rho = (q.0 - d.0).hypot(q.1 - d.1) / r;
                        (rho < 3.0).then(|| (k, profile(rho, 1.0)))
                    })
                    .collect()
            })
            .collect();
        // Normal equations (banded), projected Gauss–Seidel for a ≥ 0.
        let mut m = vec![vec![0f32; n]; n];
        let mut b = vec![0f32; n];
        for (j, row) in pr.iter().enumerate() {
            for &(k, pk) in row {
                b[k] -= pk * e[j];
                for &(l, pl) in row {
                    m[k][l] += pk * pl;
                }
            }
        }
        let mut a = vec![0f32; n];
        for _ in 0..80 {
            for k in 0..n {
                if m[k][k] <= 1e-9 {
                    continue;
                }
                let s: f32 = (0..n).filter(|&l| l != k).map(|l| m[k][l] * a[l]).sum();
                a[k] = ((b[k] - s) / m[k][k]).max(0.0);
            }
        }
        let sse: f32 = pr.iter().zip(&e).map(|(row, ej)| (ej + row.iter().map(|&(k, pk)| a[k] * pk).sum::<f32>()).powi(2)).sum();
        let model2: f32 = pr.iter().map(|row| row.iter().map(|&(k, pk)| a[k] * pk).sum::<f32>().powi(2)).sum();
        // Neighbouring pixels' noise is correlated: count 4 px as one sample (as for specks).
        let snr = (model2 / 4.0).sqrt() / noise;
        let fit = LineFit { dabs, r, a, snr };
        if best.as_ref().is_none_or(|bst| sse / (core.len() as f32) < bst.0) {
            best = Some((sse / core.len() as f32, fit));
        }
    }
    best.map(|b| b.1)
}

/// Seen in a photo: clear, and dark enough along most of its length.
pub(super) fn confirmed(f: &LineFit) -> bool {
    f.snr >= 6.0 && f.depth() >= 0.004
}
