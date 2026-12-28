use std::sync::Arc;

use iced::Task;

use super::{Application, DRAINING, Message, Mode};
use crate::prompt::Prompt;
use crate::{core, documents, file, folder, project};

/// What the user asked for that waits for an answer or for saves to finish.
pub enum Pending {
    OpenFolder(folder::Handle),
    /// A project file and its text, which parses.
    OpenProject(file::Name, Arc<String>),
    CloseFolder,
    NewProject,
    /// Close the tab of this document.
    CloseTab(documents::Id),
    Quit,
}

/// `then`, waiting for the save `step`.
pub(super) struct Drain {
    pub(super) then: Pending,
    pub(super) step: Step,
}

/// Which save a [`Drain`] waits for.
pub(super) enum Step {
    /// A document outside a folder.
    File,
    /// The project.
    Project,
    /// The folder's queued writes.
    Queue,
}

/// Why the app can't take another file action now.
pub(super) enum Busy {
    /// A question waits for an answer.
    Prompt,
    /// A dialog or the library is open.
    Dialog,
    /// The folder's writes are finishing before it is left.
    Draining,
}

impl Pending {
    /// Whether this leaves the folder, when one is open.
    pub(super) fn leaves(&self) -> bool {
        match self {
            Pending::OpenFolder(_)
            | Pending::OpenProject(..)
            | Pending::CloseFolder
            | Pending::Quit => true,
            Pending::NewProject | Pending::CloseTab(_) => false,
        }
    }
}

impl Application {
    /// Why a file action can't run now, if it can't.
    pub(super) fn busy(&self) -> Option<Busy> {
        let is_saving_project = match &self.mode {
            Mode::Project(state) => state.is_saving(),
            Mode::Folder(_) => false,
        };
        if self.prompt.is_some() {
            Some(Busy::Prompt)
        } else if self.opening_folder
            || is_saving_project
            || self.documents.is_busy()
            || self.opener.is_busy()
        {
            Some(Busy::Dialog)
        } else if self.draining.is_some() {
            Some(Busy::Draining)
        } else {
            None
        }
    }

    /// Whether a file action must wait, telling the user why unless a dialog or a question shows
    /// it.
    pub(super) fn refuse(&mut self) -> bool {
        match self.busy() {
            Some(Busy::Prompt | Busy::Dialog) => true,
            Some(Busy::Draining) => {
                self.notice = Some(DRAINING.to_owned());
                true
            }
            None => false,
        }
    }

    /// Whether a menu, a modal, a question or a dialog is in front of the panes.
    pub(super) fn is_covered(&self) -> bool {
        self.menu.is_active()
            || self.modal.is_some()
            || matches!(self.busy(), Some(Busy::Prompt | Busy::Dialog))
    }

    /// Whether anything has unsaved changes: the project or a document.
    pub(super) fn is_dirty(&self) -> bool {
        self.is_project_dirty() || !self.documents.unsaved().is_empty()
    }

    /// Whether a project is open that has unsaved changes.
    pub(super) fn is_project_dirty(&self) -> bool {
        match &self.mode {
            Mode::Project(state) => state.is_dirty(),
            Mode::Folder(_) => false,
        }
    }

    /// The documents whose unsaved changes `then` would lose.
    pub(super) fn lost(&self, then: &Pending) -> Vec<documents::Id> {
        let mut unsaved = self.documents.unsaved();
        if let Pending::CloseTab(id) = then {
            // The project's shader stays open without its tab.
            unsaved.retain(|open| open == id && !self.documents.is_main(*id));
        }
        unsaved
    }

    /// Does `then` unless the app is busy, asking first when it would lose unsaved changes.
    pub(super) fn ask(&mut self, then: Pending) -> Task<Message> {
        if self.refuse() {
            return Task::none();
        }
        let project = (self.is_project_dirty() && !matches!(then, Pending::CloseTab(_)))
            .then(|| "The project".to_owned());
        let documents = self.lost(&then);
        let documents = documents
            .iter()
            .filter_map(|id| self.documents.get(*id))
            .map(|document| document.label().to_owned());
        let names: Vec<_> = project.into_iter().chain(documents).collect();
        if names.is_empty() {
            return self.start(then);
        }
        self.raise(Prompt::Unsaved { then, names });
        Task::none()
    }

    /// Shows `prompt`, and has the folder leave its document alone until the user answers. A
    /// question while saves finish means one of them needs the user, so what waits for them
    /// doesn't run.
    pub(super) fn raise(&mut self, prompt: Prompt) {
        if let Mode::Folder(state) = &mut self.mode {
            state.hold();
        }
        self.draining = None;
        self.prompt = Some(prompt);
    }

    /// Starts `then`. Leaving a folder first writes its settings and waits for its writes.
    pub(super) fn start(&mut self, then: Pending) -> Task<Message> {
        let leave = match &mut self.mode {
            Mode::Folder(state) if then.leaves() => state
                .leave(self.uniforms.uniforms(), self.uniforms.clock())
                .map(Message::Folder),
            Mode::Folder(_) | Mode::Project(_) => return self.run(then),
        };
        self.draining = Some(Drain {
            then,
            step: Step::Queue,
        });
        Task::batch([leave, self.drain()])
    }

    /// Saves what `then` would lose outside a folder, one document after another and then the
    /// project, before it starts `then`. A failed or cancelled save leaves `then` undone.
    pub(super) fn save_before(&mut self, then: Pending) -> Task<Message> {
        if let Some(id) = self.lost(&then).first().copied() {
            self.draining = Some(Drain {
                then,
                step: Step::File,
            });
            // The user sees what the dialog is about, or what couldn't be saved.
            self.documents.reveal(id);
            // Straight to the documents: draining would refuse the save.
            return self.documents.save(id).task.map(Message::Documents);
        }
        if let Mode::Project(state) = &mut self.mode
            && state.is_dirty()
            && !matches!(then, Pending::CloseTab(_))
        {
            self.draining = Some(Drain {
                then,
                step: Step::Project,
            });
            self.notice = None;
            return state
                .save(
                    project::Target::File,
                    self.documents.shader(),
                    self.uniforms.uniforms().clone(),
                    self.uniforms.clock(),
                )
                .map(Message::Project);
        }
        self.start(then)
    }

    /// Runs what waits for the folder's writes, once they are done.
    pub(super) fn drain(&mut self) -> Task<Message> {
        if let Mode::Folder(state) = &self.mode
            && !state.is_idle()
        {
            return Task::none();
        }
        match self
            .draining
            .take_if(|drain| matches!(drain.step, Step::Queue))
        {
            Some(drain) => self.run(drain.then),
            None => Task::none(),
        }
    }

    /// Does `then`, now that nothing unsaved or unwritten stands in its way.
    fn run(&mut self, then: Pending) -> Task<Message> {
        match then {
            Pending::OpenFolder(handle) => {
                self.sessions += 1;
                self.opening_folder = true;
                let session = self.sessions;
                let settings = core::folder::Path::new(core::folder::SETTINGS)
                    .expect("invariant: the settings path is valid");

                Task::perform(folder::read(handle.clone(), settings), move |result| {
                    Message::FolderSettings {
                        session,
                        handle,
                        result,
                    }
                })
            }
            Pending::OpenProject(name, text) => match core::Project::from_json(&text) {
                Ok(project) => {
                    let events = self.leave();
                    self.load(Some(name), project);
                    self.expect_tabs();
                    events
                }
                Err(error) => {
                    self.notice = Some(format!("Could not open the project: {error}"));
                    Task::none()
                }
            },
            Pending::CloseFolder => {
                let events = self.leave();
                self.load(None, core::Project::untitled());
                events
            }
            Pending::NewProject => {
                self.notice = None;
                self.load(None, core::Project::untitled());
                Task::none()
            }
            Pending::CloseTab(id) => {
                self.documents.close(id, &mut self.analyzer);
                self.documents.focus()
            }
            // Nothing queued after this runs.
            Pending::Quit => {
                self.recent.finish();
                iced::exit()
            }
        }
    }
}
