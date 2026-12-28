//! Picking a folder or a project to open: the system's dialogs natively, the library on the web.

use std::sync::Arc;

#[cfg(not(target_arch = "wasm32"))]
pub use super::native::{Message, Opener};
#[cfg(target_arch = "wasm32")]
pub use super::web::{Message, Opener};

use super::Handle;
use crate::file;
use crate::recent::Place;

/// What the user picked.
pub enum Instruction {
    OpenFolder(Handle),
    /// A project file and its text, not yet parsed.
    OpenProject(file::Name, Arc<String>),
    /// A recent place that doesn't exist any more.
    Missing(Place),
    /// All folders and projects of the library, which the user may have renamed or deleted some of.
    #[cfg(target_arch = "wasm32")]
    Listed(Vec<Place>),
    /// Why opening failed, for the user.
    Failed(String),
}
