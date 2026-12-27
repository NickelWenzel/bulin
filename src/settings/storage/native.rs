use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::Error;
use crate::core;

/// The settings in `settings.json` under the user's config directory, or `None` when there is
/// no such file.
pub fn load() -> Result<Option<core::Settings>, Error> {
    let Some(directory) = directory() else {
        return Ok(None);
    };

    match std::fs::read_to_string(directory.join("settings.json")) {
        Ok(json) => Ok(Some(core::Settings::from_json(&json)?)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Error::Io(Arc::new(error))),
    }
}

/// Writes `settings` to `settings.json`, creating the directory. The file is replaced in one
/// step, so a write cut short leaves the previous settings in place.
pub async fn save(settings: core::Settings) -> Result<(), Error> {
    match directory() {
        Some(directory) => replace(&directory, &settings).await,
        None => Ok(()),
    }
}

/// Moves `settings.json` aside to `settings.json.bak`, so writing new settings keeps the old.
pub async fn back_up() -> Result<(), Error> {
    match directory() {
        Some(directory) => move_aside(&directory).await,
        None => Ok(()),
    }
}

fn directory() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("bulin"))
}

async fn replace(directory: &Path, settings: &core::Settings) -> Result<(), Error> {
    let temporary = directory.join("settings.json.tmp");
    async {
        tokio::fs::create_dir_all(directory).await?;
        tokio::fs::write(&temporary, settings.to_json()).await?;
        tokio::fs::rename(&temporary, directory.join("settings.json")).await
    }
    .await
    .map_err(|error| Error::Io(Arc::new(error)))
}

/// Does nothing without a `settings.json`, so backing up again after a failed write keeps the
/// backup.
async fn move_aside(directory: &Path) -> Result<(), Error> {
    match tokio::fs::rename(
        directory.join("settings.json"),
        directory.join("settings.json.bak"),
    )
    .await
    {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(Error::Io(Arc::new(error))),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn backing_up_again_after_a_failed_write_keeps_the_backup() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let stored = dir.path().join("settings.json");
        let backup = dir.path().join("settings.json.bak");
        let temporary = dir.path().join("settings.json.tmp");
        let settings = core::Settings::default();
        fs::write(&stored, "not settings").unwrap();
        // A directory in the temporary file's place makes the write fail.
        fs::create_dir(&temporary).unwrap();

        runtime.block_on(move_aside(dir.path())).unwrap();
        assert!(runtime.block_on(replace(dir.path(), &settings)).is_err());
        assert!(!stored.exists());

        fs::remove_dir(&temporary).unwrap();
        runtime.block_on(move_aside(dir.path())).unwrap();
        runtime.block_on(replace(dir.path(), &settings)).unwrap();

        assert_eq!(fs::read_to_string(&backup).unwrap(), "not settings");
        assert_eq!(fs::read_to_string(&stored).unwrap(), settings.to_json());
    }
}
