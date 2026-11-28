//! Downloadable components (`components`).

use crate::*;
use schemars::JsonSchema;
use serde::Serialize;

#[derive(Serialize, JsonSchema)]
pub struct ComponentsOut {
    pub nvidia: bool,
    /// Each component as the Settings sheet shows it (id, title, installed, latest, size, action, note, problem…).
    #[schemars(with = "Vec<serde_json::Value>")]
    pub components: Vec<serde_json::Value>,
    /// With --install: what happened.
    pub install: Option<InstallOut>,
}

#[derive(Serialize, JsonSchema)]
pub struct InstallOut {
    pub installed: Vec<String>,
    /// Downloaded; swapped in when siftshot next starts (in use now).
    pub restart: Vec<String>,
    pub errors: Vec<String>,
}

pub fn components(install: bool, only: Option<String>) -> Result<()> {
    use siftshot::components as c;
    // Finish installs that were waiting for a restart (or undo interrupted ones) before reporting.
    c::recover_all();
    say!("NVIDIA GPU: {}\nChecking for the latest versions…", if c::has_nvidia() { "yes" } else { "no" });
    let mut rows = c::check();
    if let Some(o) = &only {
        let ids: Vec<&str> = rows.iter().map(|r| r.id).collect();
        rows.retain(|r| r.id == o.as_str());
        if rows.is_empty() {
            return Err(fail(Code::NotFound, format!("no component {o:?} (one of: {})", ids.join(", "))));
        }
    }
    for r in &rows {
        say!(
            "\n{} [{}]\n  id:        {}\n  installed: {}\n  latest:    {}\n  download:  {}{}",
            r.title,
            r.action,
            r.id,
            r.installed.as_deref().unwrap_or("-"),
            r.latest.as_deref().unwrap_or("-"),
            human_bytes(r.size),
            r.note.as_deref().map(|n| format!("\n  note:      {n}")).unwrap_or_default()
        );
    }
    let mut o = ComponentsOut {
        nvidia: c::has_nvidia(),
        components: rows.iter().filter_map(|r| serde_json::to_value(r).ok()).collect(),
        install: None,
    };
    if !install {
        if out::json() {
            out::emit("components", &o)?;
        }
        return Ok(());
    }
    let mut last = std::time::Instant::now();
    let report = c::install(&rows, &mut |id, got, total, what| {
        if !what.is_empty() || last.elapsed().as_millis() > 500 {
            last = std::time::Instant::now();
            out::progress(&format!("{id}: {} / {} {what:<40}", human_bytes(got), human_bytes(total)));
        }
    });
    out::end_progress();
    let nothing = report.installed.is_empty() && report.restart.is_empty() && report.errors.is_empty();
    say!("Installed: {}", if nothing { "nothing to do".into() } else { report.installed.join(", ") });
    if !report.restart.is_empty() {
        say!("Downloaded, swapped in when siftshot next starts (in use now): {}", report.restart.join(", "));
    }
    o.install = Some(InstallOut { installed: report.installed.clone(), restart: report.restart.clone(), errors: report.errors.clone() });
    if out::json() {
        out::emit("components", &o)?;
    }
    if !report.errors.is_empty() {
        return Err(fail(Code::PartlyFailed, report.errors.join("\n")));
    }
    Ok(())
}
