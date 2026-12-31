//! The meeting engine. The rules have no network and no database, and each one is compared with the
//! TypeScript of the Electron app (`tests/parity.rs`). `tracks` touches files, and `recorder` starts the helper.

pub mod align;
pub mod devices;
pub mod frames;
pub mod merge;
pub mod names;
pub mod recorder;
pub mod repair;
pub mod repeats;
pub mod segmenter;
pub mod terms;
pub mod tracks;
