//! Where the recent places are kept: `recent.json` next to the settings on native, localStorage on
//! the web.

use super::Error;

/// The stored places, or `None` when there are none.
#[cfg(not(target_arch = "wasm32"))]
pub fn load() -> Result<Option<String>, Error> {
    let Some(directory) = directory() else {
        return Ok(None);
    };
    match std::fs::read_to_string(directory.join("recent.json")) {
        Ok(json) => Ok(Some(json)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Error::Storage(error.to_string())),
    }
}

/// Stores `json`, replacing the file in one step, so a write cut short leaves the previous one.
#[cfg(not(target_arch = "wasm32"))]
pub async fn save(json: String) -> Result<(), Error> {
    let Some(directory) = directory() else {
        return Ok(());
    };
    let temporary = directory.join("recent.json.tmp");
    async {
        tokio::fs::create_dir_all(&directory).await?;
        tokio::fs::write(&temporary, json).await?;
        tokio::fs::rename(&temporary, directory.join("recent.json")).await
    }
    .await
    .map_err(|error: std::io::Error| Error::Storage(error.to_string()))
}

/// The tests open folders all the time, which mustn't end up among the user's own.
#[cfg(not(target_arch = "wasm32"))]
fn directory() -> Option<std::path::PathBuf> {
    if cfg!(test) {
        return None;
    }
    Some(dirs::config_dir()?.join("bulin"))
}

#[cfg(target_arch = "wasm32")]
const KEY: &str = "bulin.recent";

/// The stored places, or `None` when there are none.
#[cfg(target_arch = "wasm32")]
pub fn load() -> Result<Option<String>, Error> {
    storage()?
        .get_item(KEY)
        .map_err(|error| Error::Storage(format!("{error:?}")))
}

/// Stores `json`.
#[cfg(target_arch = "wasm32")]
pub async fn save(json: String) -> Result<(), Error> {
    storage()?
        .set_item(KEY, &json)
        .map_err(|error| Error::Storage(format!("{error:?}")))
}

#[cfg(target_arch = "wasm32")]
fn storage() -> Result<web_sys::Storage, Error> {
    web_sys::window()
        .ok_or_else(|| Error::Storage("no window".to_owned()))?
        .local_storage()
        .map_err(|error| Error::Storage(format!("{error:?}")))?
        .ok_or_else(|| Error::Storage("no localStorage".to_owned()))
}
