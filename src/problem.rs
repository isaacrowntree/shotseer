//! What went wrong, as the person reads it (ADR 0030, D10: a sentence, what to do, the detail behind it).
//!
//! Every failure that reaches the app or the CLI's JSON is a [`Problem`]: its [`ProblemKind`] says which
//! class of trouble it is (the disk is full, the network is down, the file is gone…), so the UI words it
//! from one table (`app/frontend/src/lib/messages.svelte.ts`) with the action that failed ("Couldn't save
//! the flag"); `detail` keeps the raw error chain for "Details" and bug reports. Where Rust already knows
//! the plain words ("Set a photo library first."), it says them itself: kind [`ProblemKind::Said`], or
//! [`Problem::worded`] on a classified one.

use serde::Serialize;

/// The class of trouble, from the error's own kind first, then its words.
#[derive(Debug, Clone, Copy, Serialize, specta::Type, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ProblemKind {
    /// No network, or the other end can't be reached.
    Offline,
    /// A transfer stopped making progress.
    Stalled,
    /// The person (or the app on their behalf) cancelled it.
    Cancelled,
    /// A disk is full.
    Space,
    /// Not allowed: permissions, a read-only drive, security software.
    Denied,
    /// A file, folder or drive isn't there (any more).
    Missing,
    /// Something else is using it.
    Busy,
    /// The data arrived or was read damaged.
    Damaged,
    /// Rust already said it in the person's words: `sentence` is the whole message.
    Said,
    /// None of the above: the action and "Details" carry it.
    Other,
}

/// A failure as the person reads it.
#[derive(Debug, Clone, Serialize, specta::Type, PartialEq, Eq)]
pub struct Problem {
    pub kind: ProblemKind,
    /// What happened, in a plain sentence; empty when the UI words it from `kind`.
    pub sentence: String,
    /// What to do about it; empty when the UI words it from `kind`.
    pub todo: String,
    /// The raw error chain (behind "Details").
    pub detail: String,
}

impl Problem {
    /// Classify an error; the UI words it.
    pub fn of(e: &anyhow::Error) -> Problem {
        Problem { kind: kind_of(e), sentence: String::new(), todo: String::new(), detail: format!("{e:#}") }
    }

    /// A message already in the person's words.
    pub fn said(sentence: impl Into<String>) -> Problem {
        let sentence = sentence.into();
        Problem { kind: ProblemKind::Said, detail: sentence.clone(), sentence, todo: String::new() }
    }

    /// The same problem with its own words (kept the kind and detail).
    pub fn worded(mut self, sentence: impl Into<String>, todo: impl Into<String>) -> Problem {
        self.sentence = sentence.into();
        self.todo = todo.into();
        self
    }
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (self.sentence.is_empty(), self.todo.is_empty()) {
            (true, _) => f.write_str(&self.detail),
            (false, true) => f.write_str(&self.sentence),
            (false, false) => write!(f, "{} {}", self.sentence, self.todo),
        }
    }
}

impl std::error::Error for Problem {}

impl From<anyhow::Error> for Problem {
    fn from(e: anyhow::Error) -> Problem {
        Problem::of(&e)
    }
}

impl From<std::io::Error> for Problem {
    fn from(e: std::io::Error) -> Problem {
        Problem::of(&e.into())
    }
}

impl From<String> for Problem {
    fn from(s: String) -> Problem {
        Problem::said(s)
    }
}

impl From<&str> for Problem {
    fn from(s: &str) -> Problem {
        Problem::said(s)
    }
}

/// The kind of an error: its own type first (a stop, the HTTP client, I/O), then its words.
pub fn kind_of(e: &anyhow::Error) -> ProblemKind {
    use crate::components::Stopped;
    use std::io::ErrorKind as K;
    for c in e.chain() {
        if let Some(p) = c.downcast_ref::<Problem>() {
            return p.kind;
        }
        if let Some(s) = c.downcast_ref::<Stopped>() {
            return if *s == Stopped::Cancelled { ProblemKind::Cancelled } else { ProblemKind::Stalled };
        }
        if let Some(u) = c.downcast_ref::<ureq::Error>() {
            match u {
                ureq::Error::HostNotFound | ureq::Error::ConnectionFailed | ureq::Error::Timeout(_) => return ProblemKind::Offline,
                ureq::Error::Io(io) => return io_kind(io).unwrap_or(ProblemKind::Offline),
                _ => {}
            }
        }
        if let Some(io) = c.downcast_ref::<std::io::Error>() {
            if let Some(s) = io.get_ref().and_then(|i| i.downcast_ref::<Stopped>()) {
                return if *s == Stopped::Cancelled { ProblemKind::Cancelled } else { ProblemKind::Stalled };
            }
            if let Some(k) = io_kind(io) {
                return k;
            }
            if matches!(io.kind(), K::UnexpectedEof) {
                return ProblemKind::Offline;
            }
        }
    }
    let s = format!("{e:#}").to_ascii_lowercase();
    MESSAGE_CLASSES.iter().find(|(_, words)| words.iter().any(|w| s.contains(w))).map_or(ProblemKind::Other, |(k, _)| *k)
}

/// A failure's class by the words of its message, when no error kind said: first row that matches.
const MESSAGE_CLASSES: &[(ProblemKind, &[&str])] = &[
    (ProblemKind::Damaged, &["checksum", "cut short"]),
    (ProblemKind::Offline, &["dns", "lookup", "connection", "network", "timed out", "unreachable"]),
    (ProblemKind::Missing, &["no such file", "not found", "cannot find", "does not exist"]),
    (ProblemKind::Space, &["no space left", "disk full", "not enough space"]),
    (ProblemKind::Denied, &["permission denied", "access is denied", "read-only file system", "operation not permitted"]),
];

fn io_kind(io: &std::io::Error) -> Option<ProblemKind> {
    use std::io::ErrorKind as K;
    Some(match io.kind() {
        K::StorageFull | K::QuotaExceeded => ProblemKind::Space,
        K::PermissionDenied | K::ReadOnlyFilesystem => ProblemKind::Denied,
        K::NotFound => ProblemKind::Missing,
        K::ResourceBusy | K::ExecutableFileBusy | K::WouldBlock => ProblemKind::Busy,
        K::InvalidData => ProblemKind::Damaged,
        K::ConnectionRefused
        | K::ConnectionReset
        | K::ConnectionAborted
        | K::NotConnected
        | K::TimedOut
        | K::HostUnreachable
        | K::NetworkUnreachable
        | K::NetworkDown
        | K::AddrNotAvailable => ProblemKind::Offline,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Error, ErrorKind};

    #[test]
    fn kinds_come_from_the_error_then_its_words() {
        let io = |k| anyhow::Error::from(Error::from(k)).context("writing flags.json");
        assert_eq!(Problem::of(&io(ErrorKind::StorageFull)).kind, ProblemKind::Space);
        assert_eq!(Problem::of(&io(ErrorKind::PermissionDenied)).kind, ProblemKind::Denied);
        assert_eq!(Problem::of(&io(ErrorKind::NotFound)).kind, ProblemKind::Missing);
        assert_eq!(Problem::of(&anyhow::anyhow!("checksum mismatch")).kind, ProblemKind::Damaged);
        assert_eq!(Problem::of(&anyhow::anyhow!("something odd")).kind, ProblemKind::Other);
        // A problem said deeper down keeps its kind through context.
        let said = anyhow::Error::from(Problem::said("Set a photo library first.")).context("search");
        assert_eq!(Problem::of(&said).kind, ProblemKind::Said);
    }

    #[test]
    fn said_problems_are_their_own_message() {
        let p: Problem = "Set a photo library first.".into();
        assert_eq!((p.kind, p.to_string()), (ProblemKind::Said, "Set a photo library first.".to_string()));
        let w = Problem::of(&anyhow::anyhow!("x")).worded("The disk is full.", "Free some space.");
        assert_eq!(w.to_string(), "The disk is full. Free some space.");
    }
}
