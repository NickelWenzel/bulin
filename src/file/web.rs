use std::io;
use std::sync::Arc;

use iced::Subscription;
use iced::futures::{future, stream};
use serde::{Deserialize, Serialize};
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::BeforeUnloadEvent;

use super::Error;
use crate::core::library;
use crate::folder;

/// A file the user opened or saved: a project in the browser's library, or a file uploaded or
/// downloaded under its name.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Name {
    Library { id: library::Id, name: String },
    Upload(String),
}

/// The page's `beforeunload` listener, which has the browser warn until it is dropped.
struct Listener(Closure<dyn FnMut(BeforeUnloadEvent)>);

impl Drop for Listener {
    fn drop(&mut self) {
        let removed = web_sys::window().map(|window| {
            window.remove_event_listener_with_callback(
                "beforeunload",
                self.0.as_ref().unchecked_ref(),
            )
        });
        if let Some(Err(error)) = removed {
            tracing::warn!("the page still warns before it closes: {error:?}");
        }
    }
}

impl Name {
    pub fn as_str(&self) -> Option<&str> {
        Some(self.name())
    }

    pub fn file_name(&self) -> Option<&str> {
        Some(self.name())
    }

    /// The name, for the user.
    pub fn label(&self) -> String {
        self.name().to_owned()
    }

    /// Whether the file can be read again without asking the user, which an upload can't.
    pub fn is_lasting(&self) -> bool {
        self.library_id().is_some()
    }

    /// Whether `other` names the same file. Uploads of the same name may be different files.
    pub fn is_same_file(&self, other: &Name) -> bool {
        match (self.library_id(), other.library_id()) {
            (Some(id), Some(other)) => id == other,
            (Some(_) | None, _) => false,
        }
    }

    /// The library entry holding the project, if the library holds it.
    pub fn library_id(&self) -> Option<library::Id> {
        match self {
            Self::Library { id, .. } => Some(*id),
            Self::Upload(_) => None,
        }
    }

    fn name(&self) -> &str {
        match self {
            Self::Library { name, .. } | Self::Upload(name) => name,
        }
    }
}

impl Listener {
    fn new() -> Self {
        let warn = Closure::<dyn FnMut(BeforeUnloadEvent)>::new(|event: BeforeUnloadEvent| {
            event.prevent_default();
            // Some browsers warn only when the event has a return value.
            event.set_return_value("");
        });
        let added = web_sys::window().map(|window| {
            window.add_event_listener_with_callback("beforeunload", warn.as_ref().unchecked_ref())
        });
        if let Some(Err(error)) = added {
            tracing::warn!("the page can't warn before it closes: {error:?}");
        }
        Self(warn)
    }
}

/// Nothing: the browser lets a page read an upload only when the user picks it.
pub async fn read(_name: &Name) -> io::Result<String> {
    Err(io::ErrorKind::Unsupported.into())
}

pub async fn open_file() -> Result<(Name, Arc<String>), Error> {
    let picked_file = rfd::AsyncFileDialog::new()
        .set_title("Open a text file...")
        .pick_file()
        .await
        .ok_or(Error::DialogClosed)?;

    String::from_utf8(picked_file.read().await)
        .map(|contents| (Name::Upload(picked_file.file_name()), Arc::new(contents)))
        .map_err(Error::ReadFile)
}

/// Downloads `contents` under `filename`, or under a name the user picks, suggesting
/// `suggested_name`.
pub async fn save_file(
    filename: Option<Name>,
    suggested_name: &str,
    contents: String,
) -> Result<Name, Error> {
    let filename = filename.map_or(suggested_name.to_owned(), |f| f.name().to_owned());
    let file_handle = rfd::AsyncFileDialog::new()
        .set_title("Save file...")
        .set_file_name(filename)
        .save_file()
        .await
        .ok_or(Error::DialogClosed)?;

    file_handle
        .write(contents.as_bytes())
        .await
        .map(|()| Name::Upload(file_handle.file_name()))
        .map_err(Arc::new)
        .map_err(Error::Io)
}

/// Downloads `bytes` under a name the user picks, suggesting `suggested_name`.
pub async fn save_bytes(suggested_name: &str, bytes: Vec<u8>) -> Result<(), Error> {
    rfd::AsyncFileDialog::new()
        .set_title("Save file...")
        .set_file_name(suggested_name)
        .save_file()
        .await
        .ok_or(Error::DialogClosed)?
        .write(&bytes)
        .await
        .map_err(Arc::new)
        .map_err(Error::Io)
}

/// Stores the project `json` in the browser's library: under its entry when `name` is a library
/// project, otherwise as a new entry named by the user.
pub async fn save_project(name: Option<Name>, json: String) -> Result<Name, Error> {
    let (id, name) = match name {
        Some(Name::Library { id, name }) => (Some(id), name),
        Some(Name::Upload(name)) => (None, ask_name(&name)?),
        None => (None, ask_name("project")?),
    };
    let id = folder::store_project(id, name.clone(), json)
        .await
        .map_err(|error| Error::Io(Arc::new(io::Error::other(error.to_string()))))?;
    Ok(Name::Library { id, name })
}

/// A name for a new library project, suggesting `suggested`, or `DialogClosed` when the user gives
/// none.
fn ask_name(suggested: &str) -> Result<String, Error> {
    let answer = web_sys::window()
        .and_then(|window| {
            window
                .prompt_with_message_and_default("Project name", suggested)
                .ok()
        })
        .flatten();
    answer
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
        .ok_or(Error::DialogClosed)
}

/// Has the browser warn before the page closes or reloads for as long as the subscription lives. It
/// sends no messages.
pub fn warn_on_unload<Message: 'static>() -> Subscription<Message> {
    Subscription::run(|| {
        // Made here and not in the stream, so the page warns before the stream is first polled.
        let listener = Listener::new();
        stream::once(async move {
            let _listener = listener;
            future::pending().await
        })
    })
}
