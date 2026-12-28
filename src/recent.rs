//! The folders and projects the user opened last, and the one to open again on the next start.

mod storage;

use std::mem;

use iced::Task;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{file, folder};

/// The format version this build writes and reads.
const VERSION: u32 = 1;

/// How many folders are remembered, and how many projects.
const LIMIT: usize = 10;

/// A folder or a project that can be opened again.
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    Folder(folder::Handle),
    Project(file::Name),
}

/// The recent places, kept in step with what is stored.
#[derive(Debug, Default)]
pub struct State {
    list: List,
    /// What is open now.
    current: Option<Place>,
    /// What isn't stored yet, in order.
    changes: Vec<Change>,
    /// What the write in progress stores.
    saving: Vec<Change>,
}

#[derive(Debug, Clone, Default)]
pub struct List {
    /// What was open last, unless the user closed it.
    open: Option<Place>,
    /// The latest first.
    places: Vec<Place>,
}

#[derive(Debug, Clone)]
pub enum Change {
    Opened(Place),
    /// The user closed what was open.
    Closed,
    /// It doesn't exist any more.
    Missing(Place),
    /// These are all the places there are, under their current names.
    #[cfg(any(test, target_arch = "wasm32"))]
    Listed(Vec<Place>),
    Cleared,
}

#[derive(Debug, Clone)]
pub enum Message {
    /// The list as it is stored now, or `None` when there was none to change.
    Saved(Result<Option<List>, Error>),
}

/// Why the places couldn't be read or stored.
#[derive(thiserror::Error, Debug, Clone)]
pub enum Error {
    #[error("could not reach the recent folders and projects: {0}")]
    Storage(String),
    #[error("not a list of recent folders and projects: {0}")]
    Invalid(String),
}

/// The list as stored. An entry that can't be read leaves the others alone.
#[derive(Serialize, Deserialize)]
struct Stored {
    version: u32,
    #[serde(default)]
    open: Value,
    #[serde(default)]
    places: Vec<Value>,
}

impl Place {
    /// The project saved in `file`, unless it can't be read again without asking the user.
    pub fn project(file: &file::Name) -> Option<Self> {
        file.is_lasting().then(|| Self::Project(file.clone()))
    }

    pub fn is_same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Folder(one), Self::Folder(other)) => one.is_same_folder(other),
            (Self::Project(one), Self::Project(other)) => one.is_same_file(other),
            (Self::Folder(_), Self::Project(_)) | (Self::Project(_), Self::Folder(_)) => false,
        }
    }

    /// How the user tells it from the others.
    pub fn label(&self) -> String {
        match self {
            Self::Folder(handle) => handle.label(),
            Self::Project(name) => name.label(),
        }
    }
}

impl State {
    /// The stored places.
    pub fn load() -> Self {
        let list = read().unwrap_or_else(|error| {
            tracing::warn!("{error}");
            None
        });
        Self {
            list: list.unwrap_or_default(),
            ..Self::default()
        }
    }

    /// What to open on start.
    pub fn last(&self) -> Option<&Place> {
        self.list.open.as_ref()
    }

    /// The latest first.
    pub fn places(&self) -> &[Place] {
        &self.list.places
    }

    /// Whether `place` is open now.
    pub fn is_current(&self, place: &Place) -> bool {
        self.current
            .as_ref()
            .is_some_and(|current| current.is_same(place))
    }

    /// Takes in that `place` is open now, or nothing that can be opened again.
    pub fn follow(&mut self, place: Option<Place>) -> Task<Message> {
        let is_same = match (&self.current, &place) {
            (Some(current), Some(place)) => current.is_same(place),
            (None, None) => true,
            (Some(_), None) | (None, Some(_)) => false,
        };
        if is_same {
            return Task::none();
        }
        self.current = place.clone();
        self.change(place.map_or(Change::Closed, Change::Opened))
    }

    /// Makes `change` and stores it.
    pub fn change(&mut self, change: Change) -> Task<Message> {
        self.list.apply(change.clone());
        self.changes.push(change);
        self.save()
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Saved(Ok(list)) => {
                self.saving.clear();
                if let Some(list) = list {
                    self.list = list;
                    for change in &self.changes {
                        self.list.apply(change.clone());
                    }
                }
                self.save()
            }
            Message::Saved(Err(error)) => {
                tracing::warn!("{error}");
                // The next change stores them too.
                let later = mem::take(&mut self.changes);
                self.changes = mem::take(&mut self.saving);
                self.changes.extend(later);
                Task::none()
            }
        }
    }

    /// Stores the changes, one write at a time. They are made to the list as it is stored by then,
    /// since another window may have changed it.
    fn save(&mut self) -> Task<Message> {
        if !self.saving.is_empty() || self.changes.is_empty() {
            return Task::none();
        }
        self.saving = mem::take(&mut self.changes);
        let changes = self.saving.clone();
        Task::perform(
            async move {
                let list = match read() {
                    Ok(list) => list,
                    // Nothing in it can be used, so it starts over.
                    Err(Error::Invalid(_)) => Some(List::default()),
                    Err(error @ Error::Storage(_)) => return Err(error),
                };
                let is_stored = list.is_some();
                let mut list = list.unwrap_or_default();
                for change in changes {
                    list.apply(change);
                }
                storage::save(list.to_json()).await?;
                Ok(is_stored.then_some(list))
            },
            Message::Saved,
        )
    }
}

impl List {
    fn apply(&mut self, change: Change) {
        match change {
            Change::Opened(place) => {
                self.places.retain(|other| !other.is_same(&place));
                self.places.insert(0, place.clone());
                self.open = Some(place);

                let mut folders = 0;
                let mut projects = 0;
                self.places.retain(|place| {
                    let count = match place {
                        Place::Folder(_) => &mut folders,
                        Place::Project(_) => &mut projects,
                    };
                    *count += 1;
                    *count <= LIMIT
                });
            }
            Change::Closed => self.open = None,
            Change::Missing(place) => {
                self.places.retain(|other| !other.is_same(&place));
                self.open.take_if(|open| open.is_same(&place));
            }
            #[cfg(any(test, target_arch = "wasm32"))]
            Change::Listed(existing) => {
                let current = |place: &Place| existing.iter().find(|other| other.is_same(place));
                self.places = self.places.iter().filter_map(current).cloned().collect();
                self.open = self.open.as_ref().and_then(current).cloned();
            }
            Change::Cleared => self.places.clear(),
        }
    }

    fn to_json(&self) -> String {
        // A path that isn't UTF-8 has no JSON, so its folder is only remembered until the app
        // closes.
        let value = |place| serde_json::to_value(place).ok();
        serde_json::to_string_pretty(&Stored {
            version: VERSION,
            open: self.open.as_ref().and_then(value).unwrap_or_default(),
            places: self.places.iter().filter_map(value).collect(),
        })
        .expect("invariant: JSON values serialize")
    }

    fn from_json(json: &str) -> Result<Self, Error> {
        let stored: Stored =
            serde_json::from_str(json).map_err(|error| Error::Invalid(error.to_string()))?;
        if stored.version != VERSION {
            return Err(Error::Invalid(format!("version {}", stored.version)));
        }
        Ok(Self {
            open: serde_json::from_value(stored.open).ok(),
            places: stored
                .places
                .into_iter()
                .filter_map(|place| serde_json::from_value(place).ok())
                .collect(),
        })
    }
}

/// The stored list, or `None` when nothing is stored.
fn read() -> Result<Option<List>, Error> {
    storage::load()?
        .map(|json| List::from_json(&json))
        .transpose()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn folder(path: &str) -> Place {
        Place::Folder(folder::Handle::new(PathBuf::from(path)))
    }

    fn project(path: &str) -> Place {
        Place::Project(file::Name::from(path))
    }

    fn labels(list: &List) -> Vec<String> {
        list.places.iter().map(Place::label).collect()
    }

    fn list(places: impl IntoIterator<Item = Place>) -> List {
        let mut list = List::default();
        for place in places {
            list.apply(Change::Opened(place));
        }
        list
    }

    #[test]
    fn the_latest_place_comes_first_and_only_once() {
        let list = list([folder("/a"), project("/b.bulin"), folder("/a")]);

        assert_eq!(labels(&list), ["/a", "/b.bulin"]);
        assert!(list.open.unwrap().is_same(&folder("/a")));
    }

    #[test]
    fn many_folders_push_out_folders_but_no_projects() {
        let folders = (0..=LIMIT).map(|number| folder(&format!("/{number}")));
        let list = list([project("/kept.bulin")].into_iter().chain(folders));

        let labels = labels(&list);
        assert_eq!(labels.len(), LIMIT + 1);
        assert!(!labels.contains(&"/0".to_owned()));
        assert!(labels.contains(&"/kept.bulin".to_owned()));
    }

    #[test]
    fn a_closed_place_stays_recent_but_does_not_open_on_start() {
        let mut list = list([folder("/a")]);
        list.apply(Change::Closed);

        assert_eq!(labels(&list), ["/a"]);
        assert!(list.open.is_none());
    }

    #[test]
    fn a_missing_place_is_forgotten() {
        let mut list = list([folder("/a"), folder("/b")]);
        list.apply(Change::Missing(folder("/b")));

        assert_eq!(labels(&list), ["/a"]);
        assert!(list.open.is_none());
    }

    #[test]
    fn clearing_keeps_what_opens_on_start() {
        let mut list = list([folder("/a")]);
        list.apply(Change::Cleared);

        assert!(list.places.is_empty());
        assert!(list.open.is_some());
    }

    #[test]
    fn places_missing_from_all_there_are_are_forgotten() {
        let mut list = list([folder("/a"), project("/b.bulin"), folder("/c")]);
        list.apply(Change::Listed(vec![project("/b.bulin"), folder("/a")]));

        assert_eq!(labels(&list), ["/b.bulin", "/a"]);
        assert!(list.open.is_none());
    }

    #[test]
    fn a_list_reads_as_it_was_stored() {
        let list = list([folder("/ä b"), project("/b.bulin")]);
        let read = List::from_json(&list.to_json()).unwrap();

        assert_eq!(labels(&read), labels(&list));
        assert!(read.open.unwrap().is_same(&project("/b.bulin")));
    }

    #[test]
    fn an_unknown_entry_leaves_the_others_alone() {
        let json = r#"{"version": 1, "open": 3, "places": [{"server": "x"}, {"folder": "/a"}]}"#;
        let list = List::from_json(json).unwrap();

        assert_eq!(labels(&list), ["/a"]);
        assert!(list.open.is_none());
        assert!(List::from_json(r#"{"version": 2}"#).is_err());
    }

    #[test]
    fn a_place_is_stored_once_however_often_it_is_followed() {
        let mut state = State::default();

        assert_eq!(state.follow(None).units(), 0);
        assert_eq!(state.follow(Some(folder("/a"))).units(), 1);
        assert_eq!(state.follow(Some(folder("/a"))).units(), 0);
        assert_eq!(state.changes.len(), 0);
    }

    #[test]
    fn changes_during_a_write_wait_for_it_and_survive_its_failure() {
        let mut state = State::default();
        let _ = state.follow(Some(folder("/a")));
        assert_eq!(state.follow(Some(folder("/b"))).units(), 0);

        let failed = Err(Error::Storage("full".to_owned()));
        assert_eq!(state.update(Message::Saved(failed)).units(), 0);
        assert_eq!(state.changes.len(), 2);

        assert_eq!(state.follow(None).units(), 1);
        assert_eq!(state.saving.len(), 3);
    }

    #[test]
    fn what_another_window_stored_is_taken_in() {
        let mut state = State::default();
        let _ = state.follow(Some(folder("/a")));
        let _ = state.follow(Some(folder("/b")));

        let stored = list([folder("/other"), folder("/a")]);
        let _ = state.update(Message::Saved(Ok(Some(stored))));

        assert_eq!(labels(&state.list), ["/b", "/a", "/other"]);
    }
}
