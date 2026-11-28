//! The handoff to Lightroom Classic and LightCraft (ADR 0019): `siftshot edit` (the develop settings a
//! photo starts from, Lightroom's read back when Siftshot has none), `siftshot editors`, `siftshot open-in`.

use anyhow::{Context, Result};
use siftshot::develop::EditSource;
use siftshot::editors::Editor;
use std::path::PathBuf;

pub fn edit(files: &[PathBuf], json: bool) -> Result<()> {
    let mut rows = vec![];
    for f in files {
        let (edit, source, not_carried) = siftshot::develop::initial_edit(f);
        if json {
            rows.push(serde_json::json!({ "file": f.display().to_string(), "source": source, "edit": edit, "not_carried": not_carried }));
            continue;
        }
        let from = match source {
            EditSource::Siftshot => "Siftshot's edit",
            EditSource::Lightroom => "Lightroom's settings, read back from the sidecar (not saved)",
            EditSource::None => "no edit",
        };
        println!("{}: {from}", f.display());
        if source != EditSource::None {
            let mut parts: Vec<String> = siftshot::develop::SLIDERS
                .iter()
                .filter_map(|s| edit.value(s.id).filter(|v| *v != 0.0).map(|v| format!("{} {v:+}", s.label)))
                .collect();
            if let Some([x, y, w, h]) = edit.crop {
                parts.push(format!("crop {x:.3} {y:.3} {w:.3}×{h:.3}"));
            }
            println!("  {}", if parts.is_empty() { "nothing changed".to_string() } else { parts.join(", ") });
        }
        for n in &not_carried {
            println!("  not carried: {n}");
        }
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "photos": rows }))?);
    }
    Ok(())
}

pub fn editors(json: bool) -> Result<()> {
    let found = siftshot::editors::installed();
    if json {
        println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "editors": found }))?);
        return Ok(());
    }
    for e in Editor::ALL {
        match found.iter().find(|i| i.editor == e) {
            Some(i) => println!("{:<18} {}", e.name(), i.path),
            None => println!("{:<18} not installed", e.name()),
        }
    }
    Ok(())
}

pub fn open_in(editor: &str, files: &[PathBuf], json: bool) -> Result<()> {
    let e = Editor::parse(editor).with_context(|| format!("unknown editor {editor:?}: lightroom or lightcraft"))?;
    siftshot::editors::open(e, files)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "editor": e, "opened": files }))?);
    } else {
        println!("Opened {} photo{} in {}.", files.len(), if files.len() == 1 { "" } else { "s" }, e.name());
    }
    Ok(())
}
