//! `cargo xtask icons`: every icon file from the SVGs in `app/icons/src` (brand direction C, "Burst"),
//! drawn by resvg so the result is the same on every OS (no browser, no `iconutil`).
//!
//! | source | is | becomes |
//! |---|---|---|
//! | `icon.svg` | the app icon, macOS grid (824 px body in 1024, with its shadow) | `.icns` ≥ 64 px, `.ico` ≥ 40 px, 128x128.png, icon.png |
//! | `icon-small.svg` | the same drawn for 16–32 px (two frames behind, no halo) | `.icns`/`.ico` ≤ 32 px, 32x32.png (the Windows tray) |
//! | `icon-full.svg` | full bleed, the art inside the 80% safe circle | the phone library's icons, the site's apple-touch-icon |
//! | `tray-template.svg` | the menu bar's template (black, drawn by its alpha) | tray-template.png, @2x |
//! | `tile.svg` | the small mark on a dark tile | the app's sidebar/title bar logo, the site's favicon |
use anyhow::{Context, Result};
use std::path::Path;

use crate::root;

/// (source, pixel size, output relative to the repo root).
const PNGS: &[(&str, u32, &str)] = &[
    ("icon-small.svg", 32, "app/icons/32x32.png"),
    ("icon.svg", 128, "app/icons/128x128.png"),
    ("icon.svg", 512, "app/icons/icon.png"),
    ("tray-template.svg", 22, "app/icons/tray-template.png"),
    ("tray-template.svg", 44, "app/icons/tray-template@2x.png"),
    ("icon-full.svg", 180, "app/frontend/src/phone/public/icon-180.png"),
    ("icon-full.svg", 192, "app/frontend/src/phone/public/icon-192.png"),
    ("icon-full.svg", 512, "app/frontend/src/phone/public/icon-512.png"),
    ("icon-full.svg", 180, "site/img/apple-touch-icon.png"),
    ("tile.svg", 64, "site/img/favicon.png"),
    ("tile.svg", 256, "site/img/icon.png"),
];

/// SVGs used as they are.
const COPIES: &[(&str, &str)] = &[("tile.svg", "app/frontend/public/logo.svg"), ("tile.svg", "site/favicon.svg")];

/// The small drawing up to this size, the full one above.
const SMALL_MAX: u32 = 32;

/// `.icns` entries: OSType and pixel size, as `iconutil` writes them: `ic04`/`ic05` (16, 32) as ARGB,
/// the rest PNG (the @2x types are the retina variants).
const ICNS: &[(&[u8; 4], u32)] = &[
    (b"ic04", 16),
    (b"ic05", 32),
    (b"ic11", 32),
    (b"ic12", 64),
    (b"ic07", 128),
    (b"ic13", 256),
    (b"ic08", 256),
    (b"ic14", 512),
    (b"ic09", 512),
    (b"ic10", 1024),
];

const ICO: &[u32] = &[16, 20, 24, 32, 40, 48, 64, 256];

pub(crate) fn icons() -> Result<()> {
    let src = root().join("app/icons/src");
    let png = |name: &str, size: u32| render(&src.join(name), size)?.encode_png().context("encoding PNG");
    let app_name = |size: u32| if size <= SMALL_MAX { "icon-small.svg" } else { "icon.svg" };
    let app_icon = |size: u32| png(app_name(size), size);
    for (name, size, out) in PNGS {
        write(out, &png(name, *size)?)?;
    }
    for (name, out) in COPIES {
        write(out, &std::fs::read(src.join(name))?)?;
    }
    let icns: Vec<(&[u8; 4], Vec<u8>)> = ICNS
        .iter()
        .map(|(t, s)| Ok((*t, if matches!(*t, b"ic04" | b"ic05") { argb(&render(&src.join(app_name(*s)), *s)?) } else { app_icon(*s)? })))
        .collect::<Result<_>>()?;
    write("app/icons/icon.icns", &icns_file(&icns))?;
    let ico: Vec<(u32, Vec<u8>)> = ICO.iter().map(|s| Ok((*s, app_icon(*s)?))).collect::<Result<_>>()?;
    write("app/icons/icon.ico", &ico_file(&ico))?;
    Ok(())
}

fn write(rel: &str, bytes: &[u8]) -> Result<()> {
    std::fs::write(root().join(rel), bytes).with_context(|| format!("writing {rel}"))?;
    println!("→ {rel}");
    Ok(())
}

/// The SVG drawn into a `size`×`size` pixmap (its viewBox scaled to fit).
fn render(svg: &Path, size: u32) -> Result<resvg::tiny_skia::Pixmap> {
    let data = std::fs::read(svg).with_context(|| format!("reading {}", svg.display()))?;
    let tree = resvg::usvg::Tree::from_data(&data, &resvg::usvg::Options::default())
        .with_context(|| format!("{} isn't a usable SVG", svg.display()))?;
    let mut pm = resvg::tiny_skia::Pixmap::new(size, size).context("pixmap")?;
    let k = size as f32 / tree.size().width().max(tree.size().height());
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(k, k), &mut pm.as_mut());
    Ok(pm)
}

/// An `ic04`/`ic05` body: "ARGB", then the alpha, red, green and blue planes, each run-length coded.
fn argb(pm: &resvg::tiny_skia::Pixmap) -> Vec<u8> {
    let px: Vec<_> = pm.pixels().iter().map(|p| p.demultiply()).collect();
    let mut out = b"ARGB".to_vec();
    for plane in [
        |c: &resvg::tiny_skia::ColorU8| c.alpha(),
        |c: &resvg::tiny_skia::ColorU8| c.red(),
        |c: &resvg::tiny_skia::ColorU8| c.green(),
        |c: &resvg::tiny_skia::ColorU8| c.blue(),
    ] {
        out.extend(icns_rle(&px.iter().map(plane).collect::<Vec<_>>()));
    }
    out
}

/// Apple's icns run-length code: a byte b < 0x80 copies the next b + 1 bytes, b ≥ 0x80 repeats the next byte
/// b − 125 times (3…130).
fn icns_rle(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < data.len() {
        let run = data[i..].iter().take(130).take_while(|&&b| b == data[i]).count();
        if run >= 3 {
            out.extend([(run + 125) as u8, data[i]]);
            i += run;
            continue;
        }
        let start = i;
        while i < data.len() && i - start < 128 && !(i + 2 < data.len() && data[i] == data[i + 1] && data[i] == data[i + 2]) {
            i += 1;
        }
        out.push((i - start - 1) as u8);
        out.extend_from_slice(&data[start..i]);
    }
    out
}

/// An `.icns` of PNG entries: 'icns', total length, then (type, length incl. its 8-byte header, data).
fn icns_file(entries: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let body: usize = entries.iter().map(|(_, d)| 8 + d.len()).sum();
    let mut out = Vec::with_capacity(8 + body);
    out.extend_from_slice(b"icns");
    out.extend_from_slice(&((8 + body) as u32).to_be_bytes());
    for (t, d) in entries {
        out.extend_from_slice(*t);
        out.extend_from_slice(&((8 + d.len()) as u32).to_be_bytes());
        out.extend_from_slice(d);
    }
    out
}

/// An `.ico` of PNG entries (Windows Vista and later read PNG images inside an ICO).
fn ico_file(entries: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]);
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * entries.len();
    for (size, d) in entries {
        let dim = if *size >= 256 { 0 } else { *size as u8 }; // 0 means 256
        out.extend_from_slice(&[dim, dim, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes()); // colour planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        out.extend_from_slice(&(d.len() as u32).to_le_bytes());
        out.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += d.len();
    }
    for (_, d) in entries {
        out.extend_from_slice(d);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rle_round_trips() {
        let data: Vec<u8> = [vec![5; 200], (0..=255).collect(), vec![1, 1, 2, 2, 2, 3]].concat();
        let code = icns_rle(&data);
        let (mut back, mut i) = (Vec::new(), 0);
        while i < code.len() {
            let b = code[i] as usize;
            if b < 0x80 {
                back.extend_from_slice(&code[i + 1..i + 2 + b]);
                i += 2 + b;
            } else {
                back.extend(std::iter::repeat_n(code[i + 1], b - 125));
                i += 2;
            }
        }
        assert_eq!(back, data);
    }

    #[test]
    fn containers_are_well_formed() {
        let icns = icns_file(&[(b"ic07", vec![1, 2, 3])]);
        assert_eq!(&icns[..4], b"icns");
        assert_eq!(u32::from_be_bytes(icns[4..8].try_into().unwrap()) as usize, icns.len());
        assert_eq!(u32::from_be_bytes(icns[12..16].try_into().unwrap()), 11);
        let ico = ico_file(&[(16, vec![9; 5]), (256, vec![7; 3])]);
        assert_eq!(u16::from_le_bytes([ico[4], ico[5]]), 2);
        assert_eq!(ico[6 + 16], 0, "256 px is written as 0");
        let second = u32::from_le_bytes(ico[6 + 16 + 12..6 + 16 + 16].try_into().unwrap()) as usize;
        assert_eq!(&ico[second..], &[7, 7, 7]);
    }
}
