use std::sync::Arc;

use iced::Task;

use super::{Application, DRAINING, Message, Mode};
use crate::prompt::Prompt;
use crate::{core, document, file, folder, project};

/// What the user asked for that waits for an answer or for saves to finish.
pub enum Pending {
    OpenFolder(folder::Handle),
    /// A project file and its text, which parses.
    OpenProject(file::Name, Arc<String>),
    CloseFolder,
    /// A folder file to open.
    OpenDocument(core::folder::Path),
    NewProject,
    OpenFile,
    NewFile,
    Quit,
}

/// `then`, waiting for the save `step`.
pub(super) struct Drain {
    pub(super) then: Pending,
    pub(super) step: Step,
}

/// Which save a [`Drain`] waits for.
pub(super) enum Step {
    /// The document's file, picked in a dialog.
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
            Pending::OpenDocument(_)
            | Pending::NewProject
            | Pending::OpenFile
            | Pending::NewFile => false,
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

    /// Whether anything has unsaved changes: the project or its file, or the folder's document.
    pub(super) fn is_dirty(&self) -> bool {
        match &self.mode {
            Mode::Project(state) => state.is_dirty() || self.is_file_dirty(),
            Mode::Folder(_) => folder::unsaved(&self.documents),
        }
    }

    /// Whether a document is a file picked in a dialog, with unsaved changes.
    pub(super) fn is_file_dirty(&self) -> bool {
        self.documents.iter().any(|document| {
            matches!(document.location(), document::Location::File(_)) && document.is_dirty()
        })
    }

    /// Does `then` unless the app is busy, asking first when it would replace unsaved changes.
    pub(super) fn ask(&mut self, then: Pending) -> Task<Message> {
        if self.refuse() {
            return Task::none();
        }
        if self.is_dirty() {
            self.raise(Prompt::Unsaved { then });
            return Task::none();
        }
        self.start(then)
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

    /// Saves what is unsaved from `step` on, the document's file before the project, then starts
    /// `then`. A failed or cancelled save leaves `then` undone.
    pub(super) fn save_from(&mut self, then: Pending, step: Step) -> Task<Message> {
        if matches!(step, Step::File) && self.is_file_dirty() {
            self.draining = Some(Drain {
                then,
                step: Step::File,
            });
            // Straight to the documents: draining would refuse its save.
            return self.documents.save().task.map(Message::Documents);
        }
        if let Mode::Project(state) = &mut self.mode
            && state.is_dirty()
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
            Pending::OpenDocument(path) => match &mut self.mode {
                Mode::Folder(state) => state
                    .open(
                        path,
                        &mut self.documents,
                        &mut self.analyzer,
                        &self.settings,
                    )
                    .map(Message::Folder),
                Mode::Project(_) => Task::none(),
            },
            Pending::NewProject => {
                self.notice = None;
                self.load(None, core::Project::untitled());
                Task::none()
            }
            Pending::OpenFile => self.documents.open_file().map(Message::Documents),
            Pending::NewFile => {
                self.documents.new_file(&mut self.analyzer, &self.settings);
                self.program_changed();
                Task::none()
            }
            // Nothing queued after this runs.
            Pending::Quit => iced::exit(),
        }
    }
}
