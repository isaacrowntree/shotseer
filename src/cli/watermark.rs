//! `siftshot watermark list|add|set|remove|clear`: your watermarks, set once and laid by the Export
//! sheet, Publish (when ticked) and `publish … --watermark` while each is on. Several can go on one
//! photo (a studio logo bottom left, an event's bottom right). A picture is kept as Siftshot's own
//! copy in its data folder, so deleting the original (from Downloads) doesn't lose it.

use crate::cli::out::{self, Code, fail, fail_hint, say};
use anyhow::Result;
use schemars::JsonSchema;
use serde::Serialize;
use siftshot::config::Settings;
use siftshot::develop::export::Corner;
use siftshot::develop::export::watermark::{self, SavedWatermark};
use std::path::PathBuf;

/// `watermark list`.
#[derive(Serialize, JsonSchema)]
pub struct WatermarkListOut {
    /// In order (numbered from 1 by `list`, `set`, `remove`); later ones are drawn over earlier ones.
    pub watermarks: Vec<SavedWatermark>,
    /// Where Siftshot keeps its copies of watermark pictures.
    pub folder: PathBuf,
}

/// `watermark add`, `watermark set`.
#[derive(Serialize, JsonSchema)]
pub struct WatermarkChangeOut {
    /// The watermark added or changed (in a dry run: as it would be; a picture not copied yet).
    pub watermark: SavedWatermark,
    /// Its number in the list.
    pub number: usize,
    /// Every watermark after the change (unchanged in a dry run).
    pub watermarks: Vec<SavedWatermark>,
    pub dry_run: bool,
}

/// `watermark remove`, `watermark clear`.
#[derive(Serialize, JsonSchema)]
pub struct WatermarkRemoveOut {
    /// What was (or would be) removed.
    pub removed: Vec<SavedWatermark>,
    /// Every watermark left.
    pub watermarks: Vec<SavedWatermark>,
    pub dry_run: bool,
}

/// How a watermark looks, as given on the command line (None: unchanged / the default).
pub struct Look {
    pub corner: Option<String>,
    pub size: Option<f64>,
    pub opacity: Option<f64>,
    pub shadow: Option<bool>,
}

impl Look {
    fn apply(&self, w: &mut SavedWatermark) -> Result<()> {
        if let Some(c) = &self.corner {
            w.corner =
                Corner::parse(c).ok_or_else(|| fail(Code::Usage, format!("--corner takes {}", Corner::ALL.map(|c| c.id()).join(", "))))?;
        }
        if let Some(v) = self.size {
            if !(0.02..=0.6).contains(&v) {
                return Err(fail(Code::Usage, "--size is a share of the photo's width, 0.02 to 0.6 (0.12 = 12%)"));
            }
            w.size = v;
        }
        if let Some(v) = self.opacity {
            if !(0.05..=1.0).contains(&v) {
                return Err(fail(Code::Usage, "--opacity is 0.05 to 1"));
            }
            w.opacity = v;
        }
        if let Some(v) = self.shadow {
            w.shadow = v;
        }
        Ok(())
    }
}

fn describe(w: &SavedWatermark) -> String {
    let what = match &w.text {
        Some(t) => format!("the text “{t}”"),
        None => format!("the picture {}", w.image),
    };
    format!(
        "“{}”: {what}, {}, {}% of the width, {}% opacity{}, {}",
        w.name,
        w.corner.id(),
        (w.size * 100.0).round(),
        (w.opacity * 100.0).round(),
        if w.shadow { ", with a shadow" } else { "" },
        if w.on { "on" } else { "off" }
    )
}

fn usage(e: anyhow::Error) -> anyhow::Error {
    fail(Code::Usage, format!("{e:#}"))
}

fn which_one(list: &[SavedWatermark], which: &str) -> Result<usize> {
    watermark::find(list, which).ok_or_else(|| {
        fail_hint(Code::NotFound, format!("No watermark is called or numbered {which:?}."), "`siftshot watermark list` lists them.")
    })
}

pub fn list() -> Result<()> {
    let s = Settings::load();
    if s.watermarks.is_empty() {
        say!("No watermarks: `siftshot watermark add logo.png --corner bottom-left` (or Settings › Watermarks).");
    }
    for (i, w) in s.watermarks.iter().enumerate() {
        say!("{}. {}", i + 1, describe(w));
    }
    if out::json() {
        out::emit("watermark list", &WatermarkListOut { watermarks: s.watermarks, folder: watermark::watermarks_dir() })?;
    }
    Ok(())
}

pub fn add(picture: Option<PathBuf>, text: Option<String>, name: Option<String>, look: Look, on: bool, dry_run: bool) -> Result<()> {
    let mut s = Settings::load();
    let mut w = SavedWatermark { on, name: name.unwrap_or_default(), ..SavedWatermark::default() };
    look.apply(&mut w)?;
    match (&picture, &text) {
        (Some(p), None) => {
            if !p.is_file() {
                return Err(fail(Code::NotFound, format!("{} isn't there", p.display())));
            }
            let dir = watermark::watermarks_dir();
            let copy = if dry_run { watermark::planned_copy(p, &dir) } else { watermark::store_picture(p, &dir) }.map_err(usage)?;
            w.image = copy.display().to_string();
            if w.name.trim().is_empty() {
                w.name = p.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            }
        }
        (None, Some(t)) => w.text = Some(t.clone()),
        _ => return Err(fail(Code::Usage, "name a PNG, JPEG or SVG, or give --text")),
    }
    let w = if dry_run && picture.is_some() {
        // The copy isn't made in a dry run: everything else is checked.
        let mut probe = w.clone();
        probe.text = Some("x".into());
        probe.checked().map_err(usage)?;
        w
    } else {
        w.checked().map_err(usage)?
    };
    if s.watermarks.iter().any(|o| o.name.eq_ignore_ascii_case(&w.name)) {
        return Err(fail_hint(Code::Usage, format!("You already have a watermark called “{}”.", w.name), "Give this one another --name."));
    }
    let number = s.watermarks.len() + 1;
    if dry_run {
        say!("Would add {number}. {}. Nothing changed.", describe(&w));
    } else {
        s.watermarks.push(w.clone());
        s.save()?;
        say!("Added {number}. {}.", describe(&w));
    }
    if out::json() {
        out::emit("watermark add", &WatermarkChangeOut { watermark: w, number, watermarks: s.watermarks, dry_run })?;
    }
    Ok(())
}

pub fn set(which: &str, on: Option<bool>, look: Look, dry_run: bool) -> Result<()> {
    let mut s = Settings::load();
    let i = which_one(&s.watermarks, which)?;
    let mut w = s.watermarks[i].clone();
    look.apply(&mut w)?;
    if let Some(on) = on {
        w.on = on;
    }
    let w = w.checked().map_err(usage)?;
    if dry_run {
        say!("Would make {}. {}. Nothing changed.", i + 1, describe(&w));
    } else {
        s.watermarks[i] = w.clone();
        s.save()?;
        say!("{}. {}.", i + 1, describe(&w));
    }
    if out::json() {
        out::emit("watermark set", &WatermarkChangeOut { watermark: w, number: i + 1, watermarks: s.watermarks, dry_run })?;
    }
    Ok(())
}

pub fn remove(which: &str, dry_run: bool, yes: bool) -> Result<()> {
    let mut s = Settings::load();
    let i = which_one(&s.watermarks, which)?;
    let w = s.watermarks[i].clone();
    if dry_run {
        say!("Would remove {}. {}. Nothing changed.", i + 1, describe(&w));
    } else {
        out::confirm(&format!("Remove the watermark {}?", describe(&w)), yes)?;
        s.watermarks.remove(i);
        s.save()?;
        say!("Removed the watermark “{}”.", w.name);
    }
    if out::json() {
        out::emit("watermark remove", &WatermarkRemoveOut { removed: vec![w], watermarks: s.watermarks, dry_run })?;
    }
    Ok(())
}

pub fn clear(dry_run: bool, yes: bool) -> Result<()> {
    let mut s = Settings::load();
    let all = s.watermarks.clone();
    let names = all.iter().map(|w| format!("“{}”", w.name)).collect::<Vec<_>>().join(", ");
    if all.is_empty() {
        say!("No watermarks are set.");
    } else if dry_run {
        say!("Would remove {names}. Nothing changed.");
    } else {
        out::confirm(&format!("Remove every watermark ({names})?"), yes)?;
        s.watermarks.clear();
        s.save()?;
        say!("Removed {names}.");
    }
    if out::json() {
        out::emit("watermark clear", &WatermarkRemoveOut { removed: all, watermarks: s.watermarks, dry_run })?;
    }
    Ok(())
}
