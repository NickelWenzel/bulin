//! Bringing back the tabs a folder or a project had when it was last open.

use iced::Task;
use iced::futures::future::join_all;

use super::{Application, Message, Mode};
use crate::document::Location;
use crate::layout::arrangement::{self, Arrangement};
use crate::recent::Place;
use crate::{core, documents, file, folder};

/// The tabs that come back once their files are read.
pub(super) struct Restoring {
    place: Place,
    arrangement: Arrangement,
    /// The documents that opened with the place, or `None` while the folder's files are unknown.
    opened: Option<Vec<documents::Id>>,
}

impl Application {
    /// The folder or the project that is open, if it can be opened again.
    pub(super) fn place(&self) -> Option<Place> {
        match &self.mode {
            Mode::Folder(state) => Some(Place::Folder(state.handle().clone())),
            Mode::Project(state) => state.file().and_then(Place::project),
        }
    }

    /// Has the tabs come back that the folder or the project just opened had. The sidebar is as it
    /// was right away, and shows in a folder that opens for the first time.
    pub(super) fn expect_tabs(&mut self) {
        self.restoring = self.place().and_then(|place| {
            let arrangement = self.recent.arrangement(&place)?.clone();
            Some(Restoring {
                place,
                arrangement,
                opened: None,
            })
        });
        let is_collapsed = self
            .restoring
            .as_ref()
            .is_some_and(|restoring| restoring.arrangement.is_sidebar_collapsed());
        // Nothing has the keys in a folder that just opened.
        let _ = self.layout.collapse_sidebar(is_collapsed);
    }

    /// Reads the files of the tabs to come back, once. A folder's wait for its first scan, which
    /// opens its main file.
    pub(super) fn read_tabs(&mut self) -> Task<Message> {
        let folder = match &self.mode {
            Mode::Folder(state) if !state.is_scanned() => return Task::none(),
            Mode::Folder(state) => Some(state.handle().clone()),
            Mode::Project(_) => None,
        };
        let Some(restoring) = self
            .restoring
            .as_mut()
            .filter(|restoring| restoring.opened.is_none())
        else {
            return Task::none();
        };
        restoring.opened = Some(self.documents.tabs().to_vec());

        let package =
            core::program::uniforms_package(self.uniforms.time(), self.uniforms.uniforms());
        let generated = core::folder::generated(&package);
        let files = restoring.arrangement.tabs().into_iter().cloned();
        let files: Vec<_> = files
            .map(|tab| {
                let folder = folder.clone();
                let generated = tab.location().and_then(|location| {
                    let (_, text) = generated.iter().find(
                        |(path, _)| matches!(location, Location::Generated(open) if open == path),
                    )?;
                    Some(text.clone())
                });
                async move {
                    let text = match tab.location()? {
                        // The project's shader, which is open already.
                        Location::Untitled => None,
                        Location::File(name) => file::read(name).await.ok(),
                        Location::Folder(path) => folder::read(folder?, path.clone()).await.ok(),
                        Location::Generated(_) => generated,
                    }?;
                    Some((tab, text))
                }
            })
            .collect();
        let place = restoring.place.clone();
        Task::perform(join_all(files), move |files| {
            Message::TabsRead(place.clone(), files.into_iter().flatten().collect())
        })
    }

    /// Opens the tabs of `place` again from their `files`, unless the user left it meanwhile. A
    /// file that couldn't be read, most likely since it is gone, has none.
    pub(super) fn restore_tabs(
        &mut self,
        place: &Place,
        files: Vec<(arrangement::Tab, String)>,
    ) -> Task<Message> {
        let Some(Restoring {
            arrangement,
            opened,
            ..
        }) = self
            .restoring
            .take_if(|restoring| restoring.opened.is_some() && restoring.place.is_same(place))
        else {
            return Task::none();
        };

        self.documents
            .restore(files, &mut self.analyzer, &self.settings);
        let had: Vec<_> = arrangement
            .tabs()
            .into_iter()
            .filter_map(|tab| self.documents.find(tab.location()?))
            .collect();
        for id in opened.into_iter().flatten() {
            // The user had closed it.
            if !had.contains(&id) && !self.documents.is_unsaved(id) {
                self.documents.close(id, &mut self.analyzer);
            }
        }

        let task = self
            .layout
            .arrange(&arrangement, |location| self.documents.find(location));
        if let Some(id) = self.layout.front() {
            self.documents.used(id);
        }
        // Each pane shows the right tab already.
        self.documents.take_revealed();
        task.map(Message::Layout)
    }
}
