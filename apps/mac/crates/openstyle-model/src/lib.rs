//! The records and errors that Rust and Swift share.

uniffi::setup_scaffolding!("openstyle_model");

/// What the core can prove about itself and its database.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct FoundationStatus {
    pub core_version: String,
    pub data_dir: String,
    pub sqlite_version: String,
    /// `wal` in a correct database.
    pub journal_mode: String,
    pub fts5: bool,
    pub user_version: i64,
    /// The version of sqlite-vec that the database loaded.
    pub vec_version: String,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum CoreError {
    #[error("The data folder is not valid: {text}")]
    DataDir { text: String },
    #[error("The database failed: {text}")]
    Database { text: String },
}
