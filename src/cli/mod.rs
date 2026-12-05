//! The `shotseer` command line: one file per command family; `main.rs` holds the arguments.

pub mod ai;
pub mod aiedit;
pub mod components;
#[cfg(test)]
mod contract;
pub mod cull;
#[cfg(test)]
mod docs;
pub mod dust;
pub mod export;
pub mod find;
pub mod handoff;
pub mod import;
pub mod info;
pub mod lens;
pub mod lightroom;
pub mod looks;
pub mod migrate;
pub mod mobile;
pub mod out;
pub mod people;
pub mod places;
pub mod publish;
pub mod sync;
pub mod tether;
pub mod tidy;
pub mod tools;
pub mod watermark;
pub mod xmp;
