//! Implementation of the `wasmicon` CLI (docs/app-workflow.md §4).
//!
//! The decisions live in this library rather than in `main` so that tests can
//! call them (the same layout as `wasmicon-gen`).

pub mod assets;
pub mod boards;
pub mod check;
#[cfg(feature = "host")]
pub mod console;
pub mod deploy;
pub mod doctor;
pub mod flags;
pub mod fw;
pub mod manifest;
pub mod monitor;
pub mod new;
pub mod pack;
pub mod png;
pub mod run;
pub mod slots;
pub mod trace;
pub mod ui;
