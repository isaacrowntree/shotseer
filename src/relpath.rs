//! [`RelPath`]: a photo's path inside its library, the key every per-photo store uses
//! (`2026/2026-11-21 Beach/DSC00001.ARW`: `/`-separated, never absolute, no `.` or `..`).
//!
//! Built only through [`RelPath::from_abs`] (a file inside a library) or [`RelPath::parse`] (a
//! stored or received key, checked), so a key can't climb out of its library or carry this
//! computer's separators. Code that still keeps keys as `String` converts at its edge.

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RelPath(String);

impl RelPath {
    /// `path` (absolute, or relative to the working folder) as a key inside `library`; `None` when
    /// it isn't inside it (or is the library itself).
    pub fn from_abs(library: &Path, path: &Path) -> Option<RelPath> {
        let rest = path.strip_prefix(library).ok()?;
        let mut parts = vec![];
        for c in rest.components() {
            match c {
                Component::Normal(s) => parts.push(s.to_str()?.to_string()),
                Component::CurDir => {}
                _ => return None,
            }
        }
        if parts.is_empty() || parts.iter().any(|p| p.contains('/') || (cfg!(windows) && p.contains('\\'))) {
            return None;
        }
        Some(RelPath(parts.join("/")))
    }

    /// A stored or received key, checked: relative, `/`-separated, no empty, `.` or `..` parts,
    /// no drive or NUL. (A backslash is refused too: on Windows it's a separator.)
    pub fn parse(s: &str) -> Result<RelPath> {
        if s.is_empty() || s.starts_with('/') || s.contains('\\') || s.contains('\0') {
            bail!("{s:?} isn't a path inside a library");
        }
        for part in s.split('/') {
            if part.is_empty() || part == "." || part == ".." || (part.len() >= 2 && part.as_bytes()[1] == b':') {
                bail!("{s:?} isn't a path inside a library");
            }
        }
        Ok(RelPath(s.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Where this key is on this computer, inside `library` (with this system's separators).
    pub fn to_abs(&self, library: &Path) -> PathBuf {
        self.0.split('/').fold(library.to_path_buf(), |p, c| p.join(c))
    }

    /// Is this the folder `dir` itself or something inside it?
    pub fn is_in(&self, dir: &RelPath) -> bool {
        self.0 == dir.0 || (self.0.starts_with(&dir.0) && self.0.as_bytes().get(dir.0.len()) == Some(&b'/'))
    }

    /// This path with the folder `from` (which it is in) replaced by `to`.
    pub fn moved(&self, from: &RelPath, to: &RelPath) -> Option<RelPath> {
        self.is_in(from).then(|| RelPath(format!("{}{}", to.0, &self.0[from.0.len()..])))
    }

    /// The file name (last part).
    pub fn name(&self) -> &str {
        self.0.rsplit('/').next().unwrap_or(&self.0)
    }
}

impl fmt::Display for RelPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for RelPath {
    type Error = anyhow::Error;
    fn try_from(s: String) -> Result<RelPath> {
        RelPath::parse(&s)
    }
}

impl From<RelPath> for String {
    fn from(r: RelPath) -> String {
        r.0
    }
}

impl AsRef<str> for RelPath {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_only_from_paths_inside_the_library() {
        let lib = Path::new("/lib");
        assert_eq!(RelPath::from_abs(lib, Path::new("/lib/2026/a b/DSC1.ARW")).unwrap().as_str(), "2026/a b/DSC1.ARW");
        assert!(RelPath::from_abs(lib, Path::new("/other/x.jpg")).is_none());
        assert!(RelPath::from_abs(lib, lib).is_none());
        assert!(RelPath::from_abs(lib, Path::new("/lib/../x.jpg")).is_none());
        for bad in ["", "/abs", "a//b", "a/../b", "./a", "a/.", "C:/x", "a\\b", "a\0b"] {
            assert!(RelPath::parse(bad).is_err(), "{bad:?}");
        }
        let r = RelPath::parse("2026/2026-11-21/DSC1.ARW").unwrap();
        assert_eq!(r.to_abs(lib), lib.join("2026").join("2026-11-21").join("DSC1.ARW"));
        assert_eq!(r.name(), "DSC1.ARW");
        let serde: RelPath = serde_json::from_str("\"2026/x.jpg\"").unwrap();
        assert_eq!(serde.as_str(), "2026/x.jpg");
        assert!(serde_json::from_str::<RelPath>("\"../x.jpg\"").is_err());
    }

    #[test]
    fn folder_moves_match_whole_parts_only() {
        let p = |s: &str| RelPath::parse(s).unwrap();
        let (from, to) = (p("2026/2026-11-21"), p("2026/2026-11-21 Beach"));
        assert_eq!(p("2026/2026-11-21/a.jpg").moved(&from, &to), Some(p("2026/2026-11-21 Beach/a.jpg")));
        assert_eq!(p("2026/2026-11-21").moved(&from, &to), Some(to.clone()));
        assert_eq!(p("2026/2026-11-215/a.jpg").moved(&from, &to), None);
    }
}
