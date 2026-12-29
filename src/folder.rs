//! A folder the user opens: where its files are stored, the queue that writes them one at a time,
//! and the cell that keeps the document and the preview in step with them.
//!
//! Natively a folder is a directory; on the web it is an entry of the browser's library. Both
//! adapters offer the same functions and the same opener, so nothing outside this module knows
//! which one runs.

#[cfg(not(target_arch = "wasm32"))]
mod native;
pub mod opener;
mod queue;
mod state;
#[cfg(target_arch = "wasm32")]
mod web;

use std::collections::BTreeMap;

#[cfg(not(target_arch = "wasm32"))]
use native::stream;
#[cfg(not(target_arch = "wasm32"))]
pub use native::{Handle, create_dir, files, read, remove, rename, scan_dir, write};
#[cfg(test)]
pub use queue::{Op, Write};
pub use state::{Instruction, Message, State};
#[cfg(target_arch = "wasm32")]
pub(crate) use web::store_project;
#[cfg(target_arch = "wasm32")]
use web::stream;
#[cfg(target_arch = "wasm32")]
pub use web::{Handle, create_dir, files, read, remove, rename, scan, scan_dir, write};

#[cfg(not(target_arch = "wasm32"))]
use crate::core::folder::Change;
use crate::core::folder::Path;

/// Why storage couldn't read or write a file. It holds only text, so the messages carrying it can
/// cross threads.
#[derive(thiserror::Error, Debug, Clone, PartialEq)]
pub enum Error {
    #[error("the file doesn't exist")]
    Missing,
    /// The file isn't what the write expected: it holds `disk`, or nothing when `None`.
    #[error("the file changed since bulin last read it")]
    Conflict { disk: Option<String> },
    #[error("bulin may not write there ({0})")]
    Denied(String),
    /// Storage is full. On the web, exporting folders and deleting them from the library frees
    /// space.
    #[cfg_attr(
        not(target_arch = "wasm32"),
        error("there is no space left ({0}); free some and save again")
    )]
    #[cfg_attr(
        target_arch = "wasm32",
        error(
            "there is no space left ({0}); export folders you don't need, delete them from the \
             library and save again"
        )
    )]
    Quota(String),
    #[error("{0}")]
    Io(String),
}

/// What watching a folder reports.
#[derive(Debug, Clone)]
pub enum Watched {
    /// Every file whose text storage reads, read afresh: shader files and `wesl.toml` files
    /// outside the skipped directories, with `None` for text that is too large or not UTF-8.
    Scan(BTreeMap<Path, Option<String>>),
    /// Files changed by someone, bulin included.
    #[cfg(not(target_arch = "wasm32"))]
    Changes(Vec<Change>),
    /// The folder no longer exists.
    Gone,
    /// The system watches no more directories, so changes in some aren't seen.
    #[cfg(not(target_arch = "wasm32"))]
    Limited,
}
