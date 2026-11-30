//! Replacing photos already in a gallery (contract v1.2): which local photo is which gallery
//! photo, and what to do with each.
//!
//! A local photo is matched to a gallery photo by its record (which photo it became when it was
//! sent, [`super::records`]) while that photo is still in the gallery, else by file name: the
//! gallery keeps the name it was sent as (`DSC01019.jpg` for a render of `DSC01019.ARW`), so
//! the stems are compared, ignoring case. Several gallery photos with one name (a re-edit sent
//! before replacing existed): the oldest, the original, is matched. Each gallery photo matches
//! one local photo at most.
//!
//! Then, with the photo's idempotency key now ([`super::gather::content_key`]):
//! - the key is already in the gallery → **skip** (unchanged, or the same file is another photo
//!   there: replacing would make two identical photos);
//! - matched and the key differs → **replace** (with replacing asked for; otherwise it would go
//!   as a new photo, which is what `upload` without `--replace` does);
//! - not matched → **new**.

use super::RemotePhoto;
use super::records::Record;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// What happens to a local photo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    /// Uploaded as a new photo.
    New,
    /// Its new file takes over the gallery photo it matched.
    Replace,
    /// Nothing to send: this file is in the gallery already.
    Skip,
}

/// How a local photo was matched to a gallery photo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum MatchedBy {
    /// Siftshot's record of what it sent.
    Record,
    /// The file name.
    Name,
    /// Its idempotency key: the same file is in the gallery.
    Hash,
}

/// One local photo's plan.
#[derive(Debug, Clone, PartialEq, Serialize, schemars::JsonSchema)]
pub struct Item {
    pub photo: String,
    pub action: Action,
    /// The gallery photo it matched (replaced, or already there).
    pub remote_id: Option<String>,
    pub matched_by: Option<MatchedBy>,
    /// Its idempotency key now.
    pub content_hash: String,
    /// The name it goes as.
    pub file_name: String,
    /// Anything worth saying ("3 gallery photos are named DSC01019: the oldest is replaced").
    pub note: Option<String>,
}

/// The counts of a plan.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, schemars::JsonSchema)]
pub struct Counts {
    pub new: u32,
    pub replace: u32,
    pub skip: u32,
}

/// A local photo to plan: its path, idempotency key and the name it goes as.
#[derive(Debug, Clone)]
pub struct Local {
    pub photo: PathBuf,
    pub content_hash: String,
    pub file_name: String,
}

fn stem(name: &str) -> String {
    Path::new(name).file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// Plan `locals` against the gallery's photos (`remote`) and Siftshot's records of it. With
/// `replace` off, a matched photo with a new key is planned as new (as `upload` always did).
pub fn plan(locals: &[Local], remote: &[RemotePhoto], records: &[Record], replace: bool) -> Vec<Item> {
    let by_id: HashMap<&str, &RemotePhoto> = remote.iter().map(|r| (r.id.as_str(), r)).collect();
    let by_hash: HashMap<&str, &RemotePhoto> = remote.iter().filter_map(|r| r.content_hash.as_deref().map(|h| (h, r))).collect();
    let mut by_stem: HashMap<String, Vec<&RemotePhoto>> = HashMap::new();
    for r in remote {
        by_stem.entry(stem(&r.file_name)).or_default().push(r);
    }
    for v in by_stem.values_mut() {
        // Oldest first: the original upload, then copies sent later.
        v.sort_by(|a, b| a.created_at.cmp(&b.created_at).then_with(|| a.id.cmp(&b.id)));
    }
    let record_of: HashMap<&str, &Record> = records.iter().map(|r| (r.photo.as_str(), r)).collect();

    // Claims go first to records, then to exact keys, so a name match never takes a photo that
    // another local photo is known to be.
    let mut claimed: HashSet<String> = HashSet::new();
    let mut matched: Vec<Option<(String, MatchedBy)>> = vec![None; locals.len()];
    for (i, l) in locals.iter().enumerate() {
        if let Some(r) = record_of.get(l.photo.display().to_string().as_str())
            && by_id.contains_key(r.remote_id.as_str())
            && claimed.insert(r.remote_id.clone())
        {
            matched[i] = Some((r.remote_id.clone(), MatchedBy::Record));
        }
    }
    for (i, l) in locals.iter().enumerate() {
        if matched[i].is_none()
            && let Some(r) = by_hash.get(l.content_hash.as_str())
            && claimed.insert(r.id.clone())
        {
            matched[i] = Some((r.id.clone(), MatchedBy::Hash));
        }
    }
    let mut notes: Vec<Option<String>> = vec![None; locals.len()];
    for (i, l) in locals.iter().enumerate() {
        if matched[i].is_some() {
            continue;
        }
        let same = by_stem.get(&stem(&l.file_name)).map(Vec::as_slice).unwrap_or_default();
        if let Some(r) = same.iter().find(|r| !claimed.contains(&r.id)) {
            claimed.insert(r.id.clone());
            matched[i] = Some((r.id.clone(), MatchedBy::Name));
            if same.len() > 1 {
                notes[i] =
                    Some(format!("{} gallery photos are named like {}: the oldest unclaimed one is matched", same.len(), l.file_name));
            }
        }
    }

    locals
        .iter()
        .zip(matched)
        .zip(notes)
        .map(|((l, m), note)| {
            let holder = by_hash.get(l.content_hash.as_str()).map(|r| r.id.clone());
            let (action, remote_id, matched_by, note) = match (m, holder) {
                (Some((id, by)), Some(h)) if h == id => (Action::Skip, Some(id), Some(by), note),
                (Some((id, by)), Some(h)) => (
                    Action::Skip,
                    Some(h.clone()),
                    Some(MatchedBy::Hash),
                    Some(format!("matched photo {id} ({by:?}), but this file is already photo {h} in the gallery")),
                ),
                (None, Some(h)) => (Action::Skip, Some(h), Some(MatchedBy::Hash), note),
                (Some((id, by)), None) if replace => (Action::Replace, Some(id), Some(by), note),
                (Some((id, by)), None) => {
                    (Action::New, None, None, Some(format!("like photo {id} ({by:?}) in the gallery: --replace would replace it")))
                }
                (None, None) => (Action::New, None, None, note),
            };
            Item {
                photo: l.photo.display().to_string(),
                action,
                remote_id,
                matched_by,
                content_hash: l.content_hash.clone(),
                file_name: l.file_name.clone(),
                note,
            }
        })
        .collect()
}

pub fn counts(items: &[Item]) -> Counts {
    let mut c = Counts::default();
    for i in items {
        match i.action {
            Action::New => c.new += 1,
            Action::Replace => c.replace += 1,
            Action::Skip => c.skip += 1,
        }
    }
    c
}

/// Read gallery `edition`'s photos and plan `photos` against them (keys computed without
/// rendering), with Siftshot's records of it: what `upload --replace|--dry-run` and the app's
/// Publish sheet show before sending.
pub fn plan_against(
    p: &dyn super::Publisher,
    server_url: &str,
    edition: &str,
    photos: &[PathBuf],
    send: super::SendAs,
    marks: &[crate::develop::export::Watermark],
    replace: bool,
) -> anyhow::Result<(Vec<Item>, Vec<RemotePhoto>)> {
    use anyhow::Context as _;
    let remote = p.edition_photos(edition).context("reading the gallery's photos")?;
    let mut locals = vec![];
    for photo in photos {
        let (as_is, content_hash, _) = super::gather::content_key(photo, send, marks).with_context(|| photo.display().to_string())?;
        let file_name = super::gather::sent_name(photo, as_is.as_deref());
        locals.push(Local { photo: photo.clone(), content_hash, file_name });
    }
    let records = super::records::for_edition(&super::records::default_path(), server_url, edition);
    Ok((plan(&locals, &remote, &records, replace), remote))
}

/// Does gallery `edition` already have photos from Siftshot (a record of one sent, or a photo with
/// Siftshot's `blake3:` key)? Then replacing changed photos is the Publish sheet's default.
pub fn has_siftshot_photos(server_url: &str, edition: &str, remote: &[RemotePhoto]) -> bool {
    remote.iter().any(|r| r.content_hash.as_deref().is_some_and(|h| h.starts_with("blake3:")))
        || !super::records::for_edition(&super::records::default_path(), server_url, edition).is_empty()
}

/// Remember the matches of `items` whose gallery photo is known (its key as the gallery has it);
/// `only_skips`: just the photos that are there as they are. Returns how many.
pub fn remember_matches(server_url: &str, edition: &str, items: &[Item], remote: &[RemotePhoto], only_skips: bool) -> anyhow::Result<u32> {
    let recs: Vec<Record> = items
        .iter()
        .filter(|i| !only_skips || i.action == Action::Skip)
        .filter_map(|i| {
            let r = remote.iter().find(|r| Some(&r.id) == i.remote_id.as_ref())?;
            let hash = r.content_hash.clone().unwrap_or_else(|| i.content_hash.clone());
            Some(Record::new(server_url, edition, &i.photo, &r.id, &hash, &r.file_name))
        })
        .collect();
    let n = recs.len() as u32;
    super::records::remember(&super::records::default_path(), recs)?;
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remote(id: &str, name: &str, hash: &str, at: &str) -> RemotePhoto {
        RemotePhoto {
            id: id.into(),
            file_name: name.into(),
            content_hash: Some(hash.into()),
            file_size: Some(1),
            created_at: Some(at.into()),
        }
    }
    fn local(path: &str, hash: &str) -> Local {
        let p = PathBuf::from(path);
        let name = format!("{}.jpg", p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
        Local { photo: p, content_hash: hash.into(), file_name: name }
    }

    #[test]
    fn unchanged_skips_changed_replaces_unknown_is_new() {
        let gallery = [remote("r1", "DSC01019.jpg", "h1", "1"), remote("r2", "DSC01020.jpg", "h2", "1")];
        let locals = [local("/d/DSC01019.ARW", "h1"), local("/d/DSC01020.ARW", "h2-new"), local("/d/DSC01021.ARW", "h3")];
        let p = plan(&locals, &gallery, &[], true);
        assert_eq!(p.iter().map(|i| i.action).collect::<Vec<_>>(), [Action::Skip, Action::Replace, Action::New]);
        assert_eq!(p[1].remote_id.as_deref(), Some("r2"));
        assert_eq!(p[1].matched_by, Some(MatchedBy::Name));
        assert_eq!(counts(&p), Counts { new: 1, replace: 1, skip: 1 });
        // Without --replace the changed one goes as new, as before.
        let p = plan(&locals, &gallery, &[], false);
        assert_eq!(p[1].action, Action::New);
        assert!(p[1].note.as_deref().unwrap_or("").contains("--replace"));
    }

    #[test]
    fn a_record_wins_over_the_name_and_names_ignore_case() {
        let gallery = [remote("r1", "dsc01019.JPG", "h1", "1"), remote("r9", "renamed.jpg", "h9", "1")];
        let rec = Record::new("s", "e", "/d/DSC01019.ARW", "r9", "h9", "renamed.jpg");
        let p = plan(&[local("/d/DSC01019.ARW", "new")], &gallery, std::slice::from_ref(&rec), true);
        assert_eq!((p[0].action, p[0].remote_id.as_deref(), p[0].matched_by), (Action::Replace, Some("r9"), Some(MatchedBy::Record)));
        // A record of a photo deleted from the gallery falls back to the name.
        let p = plan(&[local("/d/DSC01019.ARW", "new")], &gallery[..1], &[rec], true);
        assert_eq!((p[0].remote_id.as_deref(), p[0].matched_by), (Some("r1"), Some(MatchedBy::Name)));
    }

    #[test]
    fn copies_with_one_name_match_the_oldest_and_a_file_already_there_is_skipped() {
        let gallery = [remote("copy", "DSC01019.jpg", "h-new", "2"), remote("orig", "DSC01019.jpg", "h-old", "1")];
        // The re-edit was sent as a new photo before: its file is there, nothing to send.
        let p = plan(&[local("/d/DSC01019.ARW", "h-new")], &gallery, &[], true);
        assert_eq!((p[0].action, p[0].remote_id.as_deref()), (Action::Skip, Some("copy")));
        // A newer edit replaces the original, and says there were two.
        let p = plan(&[local("/d/DSC01019.ARW", "h-newer")], &gallery, &[], true);
        assert_eq!((p[0].action, p[0].remote_id.as_deref()), (Action::Replace, Some("orig")));
        assert!(p[0].note.is_some());
        // Two local photos of one name: one replaces, the other is new (another camera's DSC01019).
        let p = plan(&[local("/a/DSC01019.ARW", "x1"), local("/b/DSC01019.ARW", "x2")], &gallery[1..], &[], true);
        assert_eq!(p.iter().map(|i| i.action).collect::<Vec<_>>(), [Action::Replace, Action::New]);
    }
}
