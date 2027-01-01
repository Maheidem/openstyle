//! The meeting engine. The rules have no network and no database, and each one is compared with the
//! TypeScript of the Electron app (`tests/parity.rs`). `tracks` touches files, and `recorder` starts the helper.

pub mod align;
pub mod calendar;
pub mod carry;
pub mod devices;
pub mod diarize;
pub mod dossier;
pub mod enhance;
pub mod folders;
pub mod frames;
pub mod import;
pub mod language;
pub mod memory;
pub mod merge;
pub mod names;
pub mod overview;
pub mod recorder;
pub mod repair;
pub mod repeats;
pub mod segmenter;
pub mod standing;
pub mod terms;
pub mod tracks;
pub mod transcribe;
pub mod voices;
pub mod works;
