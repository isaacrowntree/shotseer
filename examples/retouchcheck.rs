//! The Face retouch (`develop::retouch`, ADR 0032) on real photos, read-only: each photo's effective edit
//! rendered at full size with Wrinkles and Under-eyes at a few amounts, and 100% crops of its main face
//! written to `<out>` (`<stem>-<amount>.png`, a side-by-side `<stem>-strip.png`, and `<stem>-diff.png`, the
//! change ×4 on grey, to see that it lands on skin only and leaves no halo). The photo's own edit is used
//! without its crop and turns. Nothing is saved to the library.
//!
//! `cargo run --release --example retouchcheck -- <out> <photo>…`
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "a check run by hand: a panic is its error report")]
use image::{Rgb, RgbImage};
use shotseer::develop::{self, Edit, skin};

/// The largest connected patch of skin in the map (fractions of the photo: x0, y0, x1, y1).
fn main_face(m: &skin::SkinMap) -> Option<[f32; 4]> {
    let (w, h) = (m.w as usize, m.h as usize);
    let mut seen = vec![false; w * h];
    let mut best: Option<(usize, [usize; 4])> = None;
    for start in 0..w * h {
        if seen[start] || m.skin[start] < 64 {
            continue;
        }
        let (mut n, mut b) = (0usize, [usize::MAX, usize::MAX, 0, 0]);
        let mut stack = vec![start];
        seen[start] = true;
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            n += 1;
            b = [b[0].min(x), b[1].min(y), b[2].max(x + 1), b[3].max(y + 1)];
            for (dx, dy) in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)] {
                let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                if nx >= 0 && ny >= 0 && (nx as usize) < w && (ny as usize) < h {
                    let j = ny as usize * w + nx as usize;
                    if !seen[j] && m.skin[j] >= 64 {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
        }
        if best.is_none_or(|(bn, _)| n > bn) {
            best = Some((n, b));
        }
    }
    best.map(|(_, b)| [b[0] as f32 / w as f32, b[1] as f32 / h as f32, b[2] as f32 / w as f32, b[3] as f32 / h as f32])
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = std::path::PathBuf::from(args.first().expect("usage: retouchcheck <out> <photo>…"));
    std::fs::create_dir_all(&out).unwrap();
    let amounts: [(f32, f32, &str); 4] = [(0.0, 0.0, "0"), (50.0, 0.0, "50"), (100.0, 0.0, "100"), (60.0, 100.0, "60-eyes100")];
    for photo in &args[1..] {
        let path = std::path::Path::new(photo);
        let stem = path.file_stem().unwrap().to_string_lossy().to_string();
        let t = std::time::Instant::now();
        let Some(map) = skin::for_photo(path) else {
            println!("{stem}: no face found");
            continue;
        };
        let Some(face) = main_face(&map) else {
            println!("{stem}: no face found");
            continue;
        };
        let found = t.elapsed();
        // The photo's own edit without its crop, straighten and turns, so the output is the upright photo
        // and the map's face box is exact (the retouch follows geometry: `skin::Placed`, tested).
        let base = Edit { crop: None, angle: 0.0, quarter: 0, ..develop::effective_edit(path) };
        let d = develop::decode_for_render(path, develop::FULL).expect("decodes");
        let mut crops: Vec<RgbImage> = vec![];
        let mut crop_px = [0u32; 4];
        let t = std::time::Instant::now();
        for (a, ae, name) in amounts {
            let e = Edit { retouch: a, retouch_eyes: ae, ..base.clone() };
            let img = develop::render_decoded(path, d.clone(), &e);
            let (w, h) = img.dimensions();
            if crop_px[2] == 0 {
                // The face's box in this render (upright = output), grown.
                let ([x0, y0, x1, y1], g) = (face, 0.2);
                let (fw, fh) = (x1 - x0, y1 - y0);
                let c = [(x0 - fw * g).max(0.0), (y0 - fh * g).max(0.0), (x1 + fw * g).min(1.0), (y1 + fh * g).min(1.0)];
                crop_px = [
                    (c[0] * w as f32) as u32,
                    (c[1] * h as f32) as u32,
                    ((c[2] - c[0]) * w as f32) as u32,
                    ((c[3] - c[1]) * h as f32) as u32,
                ];
            }
            let c = image::imageops::crop_imm(&img, crop_px[0], crop_px[1], crop_px[2].min(w - crop_px[0]), crop_px[3].min(h - crop_px[1]))
                .to_image();
            c.save(out.join(format!("{stem}-{name}.png"))).unwrap();
            crops.push(c);
        }
        let per = t.elapsed() / amounts.len() as u32;
        let (cw, ch) = crops[0].dimensions();
        let mut strip = RgbImage::new(cw * crops.len() as u32, ch);
        for (i, c) in crops.iter().enumerate() {
            image::imageops::replace(&mut strip, c, (i as u32 * cw) as i64, 0);
        }
        strip.save(out.join(format!("{stem}-strip.png"))).unwrap();
        let diff = RgbImage::from_fn(cw, ch, |x, y| {
            let (a, b) = (crops[0].get_pixel(x, y), crops[2].get_pixel(x, y));
            Rgb(std::array::from_fn(|k| (128.0 + 4.0 * (b[k] as f32 - a[k] as f32)).clamp(0.0, 255.0) as u8))
        });
        diff.save(out.join(format!("{stem}-diff.png"))).unwrap();
        println!(
            "{stem}: face {:.0}×{:.0} px of the photo, map {found:.1?}, a render {per:.1?}",
            (face[2] - face[0]) * d.image.width() as f32,
            (face[3] - face[1]) * d.image.height() as f32
        );
    }
}
