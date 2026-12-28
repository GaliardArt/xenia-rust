//! Xenia Content Manager: keeps the user's own Xbox 360 games in a predictable local library
//! and tells the Dashboard and the Core what is there.
//!
//! It works only on files already on this computer. Nothing here opens a network connection.
//!
//! - [`format`]: recognizes disc images, packages and executables from their contents.
//! - [`catalog`]: metadata, kept apart from the game files.
//! - [`storage`]: library layout, copying and hashing.
//! - [`provider`]: where candidates to import come from (a folder, a manifest).
//! - [`queue`]: persistent operations with progress, pause, resume and cancel.
//! - [`manager`]: ties the parts together.
//! - [`api`]: the versioned contract other programs use.

pub mod api;
pub mod catalog;
pub mod error;
pub mod format;
pub mod manager;
pub mod provider;
pub mod queue;
pub mod storage;

pub use error::{Error, Result};
pub use manager::ContentManager;
