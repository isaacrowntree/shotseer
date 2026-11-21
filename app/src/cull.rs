//! Culling a day: stacks (bursts, brackets), sharpness, misfires and suggested picks.

use crate::prelude::*;

// ---------- culling ----------

#[tauri::command]
pub(crate) async fn cull_day(app: AppHandle, path: String) -> Res<Vec<CullDto>> {
    tauri::async_runtime::spawn_blocking(move || {
        let items = card::scan_with(Path::new(&path), false);
        let shots: Vec<(String, PathBuf)> = shots_from(&items)
            .iter()
            .filter(|(_, f)| !f.iter().any(|i| i.kind.is_video()))
            .filter_map(|(id, f)| siftshot::cull::primary(f).map(|p| (id.clone(), p)))
            .collect();
        let paths: Vec<PathBuf> = shots.iter().map(|(_, p)| p.clone()).collect();
        let state = app.state::<AppState>();
        let signals = {
            let mut guard = state.cull_cache.lock().unwrap_or_else(|p| p.into_inner());
            let cache = guard.get_or_insert_with(siftshot::cull::Cache::load);
            let s = siftshot::cull::measure_all(&paths, cache);
            cache.save();
            s
        };
        let mut report = siftshot::cull::analyse(&signals, &siftshot::cull::Options::default());
        let root = siftshot::library::root_of(Path::new(&path).join("x").as_path());
        // With a taste model, star only the day's strongest moments (about the share you usually keep).
        if let Some(root) = &root
            && let (Some(taste), Ok(store)) = (siftshot::ml::Taste::load(root), siftshot::ml::Store::open(root))
        {
            let scores: Vec<Option<f32>> = paths.iter().map(|p| store.get(p).map(|e| taste.score(&e))).collect();
            let mut cand: Vec<(usize, f32)> = report
                .verdicts
                .iter()
                .enumerate()
                .filter(|(i, v)| v.pick && scores[*i].is_some())
                .map(|(i, _)| (i, scores[i].unwrap()))
                .collect();
            if !cand.is_empty() {
                cand.sort_by(|a, b| b.1.total_cmp(&a.1));
                let keep = ((paths.len() as f32) * 0.15).ceil().max(1.0) as usize;
                let top: std::collections::HashSet<usize> = cand.iter().take(keep).map(|c| c.0).collect();
                for (i, v) in report.verdicts.iter_mut().enumerate() {
                    if scores[i].is_some() {
                        v.pick = v.pick && top.contains(&i);
                    }
                }
            }
        }
        let exported = root.as_ref().map(|r| siftshot::picks::exported_originals(r)).unwrap_or_default();
        let flags = root.map(|r| (r.clone(), siftshot::library::load_flags(&r)));
        Ok(shots
            .iter()
            .zip(report.verdicts)
            .enumerate()
            .map(|(i, ((id, p), v))| {
                let st = v.stack;
                let flag = flags.as_ref().and_then(|(root, f)| {
                    let rel = p.strip_prefix(root).ok()?.to_string_lossy().replace('\\', "/");
                    f.get(&rel).cloned()
                });
                CullDto {
                    id: id.clone(),
                    stack: st,
                    stack_size: st.map(|k| report.stacks[k].members.len()).unwrap_or(1),
                    best: st.map(|k| report.stacks[k].best == i).unwrap_or(true),
                    blurry: v.blurry,
                    misfire: v.misfire,
                    pick: v.pick,
                    reasons: v.reasons,
                    exported: flags
                        .as_ref()
                        .and_then(|(root, _)| p.strip_prefix(root).ok())
                        .is_some_and(|r| exported.contains(&r.to_string_lossy().replace('\\', "/"))),
                    flag,
                    path: p.display().to_string(),
                }
            })
            .collect())
    })
    .await
    .map_err(err)?
}
