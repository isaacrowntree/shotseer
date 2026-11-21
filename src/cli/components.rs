//! Downloadable components (`components`).

use crate::*;

pub fn components(install: bool) -> Result<()> {
    use siftshot::components as c;
    println!("NVIDIA GPU: {}\nChecking for the latest versions…", if c::has_nvidia() { "yes" } else { "no" });
    let rows = c::check();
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
    let done = c::install(&rows, &mut |id, got, total, what| {
        if !what.is_empty() || last.elapsed().as_millis() > 500 {
            last = std::time::Instant::now();
            print!("\r{id}: {} / {} {what:<40}", human_bytes(got), human_bytes(total));
            std::io::stdout().flush().ok();
        }
    })?;
    println!("\nInstalled: {}", if done.is_empty() { "nothing to do".into() } else { done.join(", ") });
    Ok(())
}
