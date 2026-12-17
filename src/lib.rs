//! `grammar`: a terminal UI for a LanguageTool server.
//!
//! Modules:
//! - [`api`]: blocking HTTP client and serde types for `/v2/check` and `/v2/languages`.
//! - [`offsets`]: LanguageTool offsets are UTF-16 code units; convert them to byte indices.
//! - [`fixes`]: per-match decisions and applying accepted replacements to the text.
//! - [`worker`]: background thread that runs checks so the UI never blocks.
//! - [`term`]: terminal setup/teardown (stdout or `/dev/tty`), panic-safe.
//! - [`config`]: `~/.config/grammar/config.toml` merged with CLI flags.
//! - [`update`]: `grammar update`, replacing the binary with the latest GitHub release.

pub mod api;
pub mod clipboard;
pub mod config;
pub mod fixes;
pub mod offsets;
pub mod term;
pub mod ui;
pub mod update;
pub mod worker;
