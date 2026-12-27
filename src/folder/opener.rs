//! Picking a folder or a project to open: the system's dialogs natively, the library on the web.

use std::sync::Arc;

#[cfg(not(target_arch = "wasm32"))]
pub use super::native::{Message, Opener};
#[cfg(target_arch = "wasm32")]
pub use super::web::{Message, Opener};

use super::Handle;
use crate::file;

/// What the user picked.
pub enum Instruction {
    OpenFolder(Handle),
    /// A project file and its text, not yet parsed.
    OpenProject(file::Name, Arc<String>),
    /// Why opening failed, for the user.
    Failed(String),
}
