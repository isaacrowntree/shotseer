//! Downloadable components (`components`).

use crate::*;

pub fn components(install: bool, only: Option<String>) -> Result<()> {
    use siftshot::components as c;
    // Finish installs that were waiting for a restart (or undo interrupted ones) before reporting.
    c::recover_all();
    println!("NVIDIA GPU: {}\nChecking for the latest versions…", if c::has_nvidia() { "yes" } else { "no" });
    let mut rows = c::check();
    if let Some(o) = &only {
        rows.retain(|r| r.id == o.as_str());
        anyhow::ensure!(!rows.is_empty(), "no component {o:?}");
    }
    for r in &rows {
        println!(
            "\n{} [{}]\n  installed: {}\n  latest:    {}\n  download:  {}{}",
            r.title,
            r.action,
            r.installed.as_deref().unwrap_or("-"),
            r.latest.as_deref().unwrap_or("-"),
            human_bytes(r.size),
            r.note.as_deref().map(|n| format!("\n  note:      {n}")).unwrap_or_default()
        );
    }
    if !install {
        return Ok(());
    }
    let mut last = std::time::Instant::now();
    let report = c::install(&rows, &mut |id, got, total, what| {
        if !what.is_empty() || last.elapsed().as_millis() > 500 {
            last = std::time::Instant::now();
            print!("\r{id}: {} / {} {what:<40}", human_bytes(got), human_bytes(total));
            std::io::stdout().flush().ok();
        }
    });
    let nothing = report.installed.is_empty() && report.restart.is_empty() && report.errors.is_empty();
    println!("\nInstalled: {}", if nothing { "nothing to do".into() } else { report.installed.join(", ") });
    if !report.restart.is_empty() {
        println!("Downloaded, swapped in when siftshot next starts (in use now): {}", report.restart.join(", "));
    }
    if !report.errors.is_empty() {
        anyhow::bail!("{}", report.errors.join("\n"));
    }
    Ok(())
}
