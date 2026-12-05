//! `shotseer looks`: Edit's looks from the command line (stream UICLUB, ADR 0028), through the same
//! library code as the app (`develop::looks`): list them, apply one to photos at an amount (adaptive
//! ones made per photo with the keep-out and lift checks), save an edit as a look of yours, rename,
//! delete, favour.

use crate::cli::out::{self, Code, fail, fail_hint, say};
use anyhow::Result;
use schemars::JsonSchema;
use serde::Serialize;
use shotseer::develop::autoface::{Check, Fixed};
use shotseer::develop::history::Tool;
use shotseer::develop::looks::{self, LookInfo};
use std::path::{Path, PathBuf};

/// `looks list --json`.
#[derive(Serialize, JsonSchema)]
pub struct LooksListOut {
    /// Built-in first, then yours (favourites first).
    pub looks: Vec<LookInfo>,
    /// Where yours are kept.
    pub file: PathBuf,
}

/// `looks apply --json`.
#[derive(Serialize, JsonSchema)]
pub struct LooksApplyOut {
    pub look: String,
    /// Percent of the look's change (100: as made).
    pub amount: f32,
    pub done: Vec<LookRow>,
    /// Photos it couldn't be made on, with why.
    pub failed: Vec<LookFailed>,
    /// The photos whose check isn't ok (a face may be missed, the lift misses part of someone): the
    /// ones to look at.
    pub needs_look: Vec<PathBuf>,
    pub dry_run: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct LookRow {
    pub file: PathBuf,
    /// What changed, in words.
    pub what: String,
    /// The keep-out check with the lift check (adaptive looks; null for a plain one).
    pub check: Option<Check>,
    /// Keep-outs the fix added or grew.
    pub fixed: Vec<Fixed>,
}

#[derive(Serialize, JsonSchema)]
pub struct LookFailed {
    pub file: PathBuf,
    pub why: String,
}

/// `looks save|rename|delete|favourite --json`.
#[derive(Serialize, JsonSchema)]
pub struct LooksChangeOut {
    /// The look as it is now (null once deleted).
    pub look: Option<LookInfo>,
    /// The name deleted, if any.
    pub deleted: Option<String>,
    pub dry_run: bool,
}

fn photo(f: &Path) -> Result<PathBuf> {
    if !f.is_file() {
        return Err(fail(Code::NotFound, format!("{} isn't there", f.display())));
    }
    if shotseer::library::root_of(f).is_none() {
        return Err(fail(Code::NotALibrary, format!("{} isn't in a Shotseer library", f.display())));
    }
    Ok(shotseer::develop::edit_key(f))
}

fn look_of(name: &str) -> Result<LookInfo> {
    looks::find(name).ok_or_else(|| fail_hint(Code::NotFound, format!("no look called \"{name}\""), "See them with `shotseer looks list`."))
}

fn yours(name: &str) -> Result<LookInfo> {
    match looks::find(name) {
        Some(i) if i.group == looks::LookGroup::Yours => Ok(i),
        Some(_) => Err(fail(Code::Usage, format!("\"{name}\" is a built-in look: only yours can be changed"))),
        None => Err(fail_hint(Code::NotFound, format!("no look of yours called \"{name}\""), "See them with `shotseer looks list`.")),
    }
}

pub fn list() -> Result<()> {
    let all = looks::list();
    if out::json() {
        return out::emit("looks list", &LooksListOut { looks: all, file: looks::path() });
    }
    for l in &all {
        let group = if l.group == looks::LookGroup::BuiltIn { "built-in" } else { "yours" };
        println!(
            "{}{}  ({group}{})  {}",
            l.name,
            if l.favourite { " ★" } else { "" },
            if l.adaptive { ", per photo" } else { "" },
            l.about
        );
    }
    Ok(())
}

pub fn apply(name: String, files: Vec<PathBuf>, amount: f32, dry_run: bool, yes: bool) -> Result<()> {
    let info = look_of(&name)?;
    if !(0.0..=looks::AMOUNT_MAX).contains(&amount) {
        return Err(fail(Code::Usage, format!("--amount is 0 to {} (percent)", looks::AMOUNT_MAX)));
    }
    let files: Vec<PathBuf> = files.iter().map(|f| photo(f)).collect::<Result<_>>()?;
    if files.is_empty() {
        return Err(fail(Code::Usage, "name the photos to apply it to"));
    }
    if !dry_run {
        out::confirm(&format!("Apply \"{}\" to {} photo(s)?", info.name, files.len()), yes)?;
    }
    let engine = shotseer::faces::Engine::load();
    let (mut done, mut failed) = (vec![], vec![]);
    // One photo at a time: the edits and caches are written per photo.
    for (i, f) in files.iter().enumerate() {
        out::progress(&format!("{} {}/{}: {}", info.name, i + 1, files.len(), f.display()));
        let r = if dry_run {
            looks::make(f, &info.id, looks::Mode::Full, engine.as_ref()).map(|m| {
                let after = looks::amount(&m.before, &m.edit, amount);
                LookRow { file: m.file, what: shotseer::develop::history::describe(&m.before, &after), check: m.check, fixed: m.fixed }
            })
        } else {
            looks::apply(f, &info.id, amount, engine.as_ref()).map(|a| LookRow {
                file: a.file,
                what: a.what,
                check: a.check,
                fixed: a.fixed,
            })
        };
        match r {
            Ok(row) => done.push(row),
            Err(e) => failed.push(LookFailed { file: f.clone(), why: format!("{e:#}") }),
        }
    }
    out::end_progress();
    let needs_look: Vec<PathBuf> = done.iter().filter(|r| r.check.as_ref().is_some_and(|c| !c.ok)).map(|r| r.file.clone()).collect();
    for r in &done {
        say!("{}{}: {}", r.file.display(), if dry_run { " (dry run)" } else { "" }, r.what);
        if let Some(c) = r.check.as_ref().filter(|c| !c.ok) {
            say!("  needs a look: {}", c.why.clone().unwrap_or_default());
        }
    }
    for f in &failed {
        say!("{}: not applied, {}", f.file.display(), f.why);
    }
    if out::json() {
        out::emit("looks apply", &LooksApplyOut { look: info.name, amount, done, failed, needs_look, dry_run })?;
    }
    Ok(())
}

/// Tools by their names ("light,colour,profile,lens,mask").
fn tools_of(list: &str) -> Result<Vec<Tool>> {
    list.split(',')
        .map(|t| t.trim().to_lowercase())
        .filter(|t| !t.is_empty())
        .map(|t| {
            let t = if t == "color" { "colour".to_string() } else { t };
            serde_json::from_value::<Tool>(serde_json::Value::String(t.clone())).ok().filter(|x| looks::LOOK_TOOLS.contains(x)).ok_or_else(
                || {
                    fail_hint(
                        Code::Usage,
                        format!("--tools: \"{t}\" isn't one a look carries"),
                        "Tools: profile, light, colour, lens, mask.",
                    )
                },
            )
        })
        .collect()
}

pub fn save(name: String, from: PathBuf, tools: String, dry_run: bool) -> Result<()> {
    let from = photo(&from)?;
    let tools = tools_of(&tools)?;
    let edit = shotseer::develop::effective_edit(&from);
    let look = if dry_run {
        LookInfo {
            id: format!("yours:{}", name.trim()),
            name: name.trim().into(),
            group: looks::LookGroup::Yours,
            about: String::new(),
            adaptive: false,
            favourite: false,
            tools,
        }
    } else {
        looks::save(&name, &edit, &tools).map_err(|e| fail(Code::Usage, format!("{e:#}")))?
    };
    say!("{}look \"{}\" saved from {}", if dry_run { "(dry run) " } else { "" }, look.name, from.display());
    if out::json() {
        out::emit("looks save", &LooksChangeOut { look: Some(look), deleted: None, dry_run })?;
    }
    Ok(())
}

pub fn rename(name: String, to: String, dry_run: bool) -> Result<()> {
    let mut look = yours(&name)?;
    if dry_run {
        look.name = to.trim().into();
    } else {
        look = looks::rename(&look.name, &to).map_err(|e| fail(Code::Usage, format!("{e:#}")))?;
    }
    say!("{}renamed to \"{}\"", if dry_run { "(dry run) " } else { "" }, look.name);
    if out::json() {
        out::emit("looks rename", &LooksChangeOut { look: Some(look), deleted: None, dry_run })?;
    }
    Ok(())
}

pub fn delete(name: String, dry_run: bool, yes: bool) -> Result<()> {
    let look = yours(&name)?;
    if !dry_run {
        out::confirm(&format!("Delete your look \"{}\"?", look.name), yes)?;
        looks::delete(&look.name)?;
    }
    say!("{}deleted \"{}\"", if dry_run { "(dry run) " } else { "" }, look.name);
    if out::json() {
        out::emit("looks delete", &LooksChangeOut { look: None, deleted: Some(look.name), dry_run })?;
    }
    Ok(())
}

pub fn favourite(name: String, off: bool, dry_run: bool) -> Result<()> {
    let mut look = yours(&name)?;
    if dry_run {
        look.favourite = !off;
    } else {
        look = looks::favourite(&look.name, !off)?;
    }
    say!("{}\"{}\" {}", if dry_run { "(dry run) " } else { "" }, look.name, if off { "no longer a favourite" } else { "is a favourite" });
    if out::json() {
        out::emit("looks favourite", &LooksChangeOut { look: Some(look), deleted: None, dry_run })?;
    }
    Ok(())
}
