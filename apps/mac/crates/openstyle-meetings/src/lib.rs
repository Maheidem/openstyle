//! The meeting engine. These modules are rules without files, network or database, and each one is
//! compared with the TypeScript of the Electron app (`tests/parity.rs`).

pub mod align;
pub mod merge;
pub mod names;
pub mod repair;
pub mod repeats;
pub mod segmenter;
pub mod terms;
