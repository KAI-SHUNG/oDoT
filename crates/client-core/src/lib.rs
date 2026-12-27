//! Shared pure client domain logic for oDoT clients (Web and Windows).
//!
//! This crate depends only on `protocol` (plus lightweight value crates like `serde`/`thiserror`)
//! and must stay completely free of DOM, Leptos, Tauri, HTTP clients, and SQLite dependencies.

pub mod action;
pub mod calendar;
pub mod history;
pub mod notification;
pub mod sync;
pub mod update;
pub mod views;
pub mod workspace;

pub use action::*;
pub use calendar::*;
pub use history::*;
pub use notification::*;
pub use sync::*;
pub use update::*;
pub use views::*;
pub use workspace::*;
