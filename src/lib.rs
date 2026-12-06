//! shotseer — an idempotent camera-card importer (and, later, culler).
//!
//! The pipeline is deliberately split into pure, reusable stages so more
//! "Lightroom-like" passes (culling, burst grouping, ratings) can slot in later:
//!
//! 1. [`card`]    — find camera cards (Sony `DCIM/NNNMSDCF`, `M4ROOT`)
//! 2. [`media`]   — classify files, read shot time from EXIF (no full-file reads)
//! 3. [`library`] — index the destination: content hashes + an import ledger
//! 4. [`plan`]    — decide what to copy where (dedupe, RAW/JPEG rule, day folders)
//! 5. [`plan::execute`] — copy safely (temp file + rename), record the ledger
//!
//! Nothing in this crate ever writes to or deletes from the source card.

pub mod adopt;
pub mod api;
#[cfg(target_os = "macos")]
pub mod apple;
pub mod awake;
pub mod browse;
pub mod card;
pub mod catalog;
pub mod collections;
pub mod components;
pub mod config;
pub mod coverage;
pub mod cull;
pub mod cullday;
pub mod develop;
pub mod dng;
pub mod duplicates;
pub mod dust;
pub mod editors;
pub mod exports;
pub mod faces;
pub mod find;
#[cfg(any(fuzzing, test))]
pub mod fuzz;
pub mod handoff;
pub mod heif;
pub mod horizon;
pub mod keywords;
pub mod lens;
pub mod library;
pub mod lightroom;
pub mod masks;
pub mod matchset;
pub mod media;
pub mod merge;
pub mod ml;
#[cfg(target_os = "macos")]
pub mod mlx_siglip;
pub mod mobile;
pub mod ocr;
#[cfg(windows)]
pub mod ocr_windows;
pub mod old_name;
pub mod people;
pub mod photo_state;
pub mod picks;
pub mod places;
pub mod plan;
pub mod preview;
pub mod problem;
pub mod publish;
pub mod rawdev;
pub mod records;
pub mod relpath;
pub mod segments;
pub mod share;
#[cfg(windows)]
pub mod share_windows;
pub mod stacks;
pub mod stats;
pub mod storage;
pub mod sync;
pub mod testkit;
pub mod tether;
pub mod thumbs;
pub mod timeline;
pub mod tools;
pub mod trash;
pub mod util;
pub mod video;
pub mod xmp;

pub use config::Settings;
pub use plan::{Mode, Plan, PlanOptions, Progress, Stream};
