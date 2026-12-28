use std::path::{Path, PathBuf};
use std::sync::Arc;

use iced::Subscription;
use serde::{Deserialize, Serialize};

use super::Error;
use crate::core::library;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Name(PathBuf);

impl Name {
    pub fn as_str(&self) -> Option<&str> {
        self.0.to_str()
    }

    pub fn file_name(&self) -> Option<&str> {
        self.0.file_name()?.to_str()
    }

    /// The path, for the user.
    pub fn label(&self) -> String {
        display(&self.0)
    }

    /// Whether the file can be read again without asking the user, which a path always can.
    pub fn is_lasting(&self) -> bool {
        true
    }

    /// Whether `other` names the same file.
    pub fn is_same_file(&self, other: &Name) -> bool {
        self.0 == other.0
    }

    /// Nothing: a file on disk isn't in the browser's library.
    pub fn library_id(&self) -> Option<library::Id> {
        None
    }
}

#[cfg(test)]
impl From<&str> for Name {
    fn from(path: &str) -> Self {
        Self(PathBuf::from(path))
    }
}

/// `path` for the user, with `~` for the home directory.
pub fn display(path: &Path) -> String {
    let home =
        dirs::home_dir().and_then(|home| Some(Path::new("~").join(path.strip_prefix(home).ok()?)));
    home.as_deref().unwrap_or(path).display().to_string()
}

/// The text of the file `name`.
pub async fn read(name: &Name) -> std::io::Result<String> {
    tokio::fs::read_to_string(&name.0).await
}

pub async fn open_file() -> Result<(Name, Arc<String>), Error> {
    let picked_file = rfd::AsyncFileDialog::new()
        .set_title("Open a text file...")
        .pick_file()
        .await
        .ok_or(Error::DialogClosed)?;

    let path = picked_file.into();

    tokio::fs::read_to_string(&path)
        .await
        .map(|contents| (Name(path), Arc::new(contents)))
        .map_err(Arc::new)
        .map_err(Error::Io)
}

/// Writes `contents` to `path`, or to a file the user picks, suggesting `suggested_name`.
pub async fn save_file(
    path: Option<Name>,
    suggested_name: &str,
    contents: String,
) -> Result<Name, Error> {
    let path = if let Some(path) = path {
        path.0
    } else {
        rfd::AsyncFileDialog::new()
            .set_file_name(suggested_name)
            .save_file()
            .await
            .as_ref()
            .map(rfd::FileHandle::path)
            .map(Path::to_owned)
            .ok_or(Error::DialogClosed)?
    };

    tokio::fs::write(&path, contents)
        .await
        .map(|()| Name(path))
        .map_err(Arc::new)
        .map_err(Error::Io)
}

/// Writes the project `json` to `path`, or to a file the user picks.
pub async fn save_project(path: Option<Name>, json: String) -> Result<Name, Error> {
    save_file(path, "project.bulin", json).await
}

/// Nothing: closing the window asks first through its close request.
pub fn warn_on_unload<Message>() -> Subscription<Message> {
    Subscription::none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_under_the_home_directory_start_with_a_tilde() {
        let home = dirs::home_dir().unwrap();

        assert_eq!(display(&home.join("shaders")), "~/shaders");
        assert_eq!(display(Path::new("/elsewhere")), "/elsewhere");
    }

    #[test]
    fn save_project_writes_to_a_known_path() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sky.bulin");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();

        let name = runtime
            .block_on(save_project(
                Some(Name::from(path.to_str().unwrap())),
                "{}".to_owned(),
            ))
            .unwrap();

        assert_eq!(name.0, path);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{}");
    }
}
