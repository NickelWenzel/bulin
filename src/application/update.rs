use iced::advanced::widget::operate;
use iced::advanced::widget::operation::focusable;
use iced::time::Instant;
use iced::widget::operation;

use super::transition::{Busy, Step};
use super::*;
use crate::action::Action;

impl Application {
    pub fn update(&mut self, message: Message, now: Instant) -> Task<Message> {
        match message {
            Message::Document(message) => {
                let action = self
                    .document
                    .update(message, now, &mut self.analyzer, &self.settings);
                self.document_updated(action)
            }
            Message::Save => self.save(),
            Message::Uniforms(message) => {
                let action = self.uniforms.update(message);
                let task = action.task.map(Message::Uniforms);
                match action.instruction {
                    Some(uniforms::Instruction::Edited) => {
                        self.viewer.set_values(core::program::bytes(
                            self.uniforms.time(),
                            self.uniforms.uniforms(),
                        ));
                        match &mut self.mode {
                            Mode::Folder(state) => {
                                state.edited(self.uniforms.uniforms(), self.uniforms.clock(), now)
                            }
                            Mode::Project(state) => state.uniforms_edited(),
                        }
                        task
                    }
                    Some(uniforms::Instruction::Ticked) => {
                        self.viewer.set_values(core::program::bytes(
                            self.uniforms.time(),
                            self.uniforms.uniforms(),
                        ));
                        if let Mode::Folder(state) = &mut self.mode {
                            state.ticked(self.uniforms.clock());
                        }
                        task
                    }
                    Some(uniforms::Instruction::Layout) => {
                        self.program_changed();
                        match &mut self.mode {
                            Mode::Folder(state) => Task::batch([
                                task,
                                state
                                    .layout_changed(self.uniforms.uniforms(), self.uniforms.clock())
                                    .map(Message::Folder),
                            ]),
                            Mode::Project(state) => {
                                state.uniforms_edited();
                                task
                            }
                        }
                    }
                    None => task,
                }
            }
            Message::Layout(message) => {
                self.layout.update(message);
                Task::none()
            }
            Message::Titlebar(message) => {
                let action = self.titlebar.update(message);
                let task = action.task.map(Message::Titlebar);
                match action.instruction {
                    Some(titlebar::Instruction::Close) => {
                        Task::batch([task, self.ask(Pending::Quit)])
                    }
                    None => task,
                }
            }
            Message::Project(message) => {
                let Mode::Project(state) = &mut self.mode else {
                    return Task::none();
                };
                let action =
                    state.update(message, &self.document.content(), self.uniforms.uniforms());
                let task = action.task.map(Message::Project);
                let saved = match action.instruction {
                    Some(project::Instruction::Saved) => true,
                    Some(project::Instruction::Failed(reason)) => {
                        if reason.is_some() {
                            self.notice = reason;
                        }
                        false
                    }
                    None => return task,
                };

                // Only a Save answered at a prompt waits for the project; a failed or cancelled
                // save leaves what waits undone.
                match self
                    .draining
                    .take_if(|drain| matches!(drain.step, Step::Project))
                {
                    Some(drain) if saved => Task::batch([task, self.start(drain.then)]),
                    Some(_) | None => task,
                }
            }
            Message::Folder(message) => {
                let Mode::Folder(state) = &mut self.mode else {
                    return Task::none();
                };
                let action = state.update(
                    message,
                    now,
                    &mut self.document,
                    &mut self.analyzer,
                    &self.settings,
                    &mut self.notice,
                );
                let task = action.task.map(Message::Folder);
                match action.instruction {
                    Some(folder::Instruction::ProgramChanged) => self.program_changed(),
                    // The change that asks may be one the program reads.
                    Some(folder::Instruction::Ask(prompt)) => {
                        self.program_changed();
                        self.raise(prompt);
                    }
                    Some(folder::Instruction::Failed(reason)) => {
                        self.notice = Some(reason);
                        self.draining = None;
                    }
                    None => {}
                }
                // A completion can finish the queue whatever else it reports.
                Task::batch([task, self.drain()])
            }
            Message::Opener(message) => {
                let action = self.opener.update(message);
                let task = action.task.map(Message::Opener);
                let then = match action.instruction {
                    Some(folder::opener::Instruction::OpenFolder(handle)) => {
                        Some(Pending::OpenFolder(handle))
                    }
                    Some(folder::opener::Instruction::OpenProject(name, text)) => {
                        match core::Project::from_json(&text) {
                            Ok(_) => Some(Pending::OpenProject(name, text)),
                            Err(error) => {
                                self.notice = Some(format!("Could not open the project: {error}"));
                                None
                            }
                        }
                    }
                    Some(folder::opener::Instruction::Failed(notice)) => {
                        self.notice = Some(notice);
                        None
                    }
                    None => None,
                };
                let Some(then) = then else {
                    return task;
                };
                // The window stays usable while the user picks, so what is unsaved may have
                // changed.
                Task::batch([task, self.ask(then)])
            }
            Message::Prompt(answer) => self.answer(answer),

            Message::DismissNotice => {
                self.notice = None;
                Task::none()
            }
            Message::CloseModal => match self.modal.take() {
                Some(_) => operation::focus(EDITOR),
                None => Task::none(),
            },
            Message::Escape => match self.busy() {
                Some(Busy::Prompt) => self.answer(Answer::Cancel),
                Some(Busy::Dialog) if self.opener.is_busy() => {
                    self.opener.close();
                    Task::none()
                }
                Some(Busy::Dialog | Busy::Draining) | None => match self.modal.take() {
                    Some(_) => operation::focus(EDITOR),
                    None => Task::none(),
                },
            },
            Message::Menu(message) => {
                self.menu = None;
                let task = match message {
                    menu::Message::Show(title) => {
                        self.menu = Some(title);
                        // The editor would otherwise keep taking keys behind the menu.
                        return operate(focusable::unfocus());
                    }
                    // A press that closes the menu may have focused something else.
                    menu::Message::Close => {
                        return operate(focusable::count()).then(|count| match count.focused {
                            Some(_) => Task::none(),
                            None => operation::focus(EDITOR),
                        });
                    }
                    menu::Message::ToggleInlayHints => {
                        self.settings.editor.inlay_hints = !self.settings.editor.inlay_hints;
                        self.settings_changed(now)
                    }
                    menu::Message::ToggleWhitespace => {
                        self.settings.editor.render_whitespace =
                            !self.settings.editor.render_whitespace;
                        self.settings_changed(now)
                    }
                    menu::Message::Settings => {
                        self.modal = Some(Modal::Settings(settings::State::new()));
                        return Task::none();
                    }
                    // The find bar takes focus as it opens.
                    menu::Message::Find => {
                        let action = self.document.find(now, &mut self.analyzer);
                        return self.document_updated(action);
                    }
                    menu::Message::Replace => {
                        let action = self.document.replace(now, &mut self.analyzer);
                        return self.document_updated(action);
                    }
                    menu::Message::Undo => {
                        let action = self.document.undo(now, &mut self.analyzer);
                        self.document_updated(action)
                    }
                    menu::Message::Redo => {
                        let action = self.document.redo(now, &mut self.analyzer);
                        self.document_updated(action)
                    }
                    menu::Message::OpenFile => self.ask(Pending::OpenFile),
                    menu::Message::NewFile => self.ask(Pending::NewFile),
                    menu::Message::SaveFile => self.save(),
                    menu::Message::SaveFileAs => {
                        // Its dialog answering after a project switch would land in the new
                        // project.
                        if self.refuse() {
                            Task::none()
                        } else {
                            self.document.save_as().map(Message::Document)
                        }
                    }
                    // What is unsaved is asked about once the user picked something to open.
                    menu::Message::OpenProject => {
                        if self.refuse() {
                            Task::none()
                        } else {
                            self.notice = None;
                            self.opener.open_project().map(Message::Opener)
                        }
                    }
                    menu::Message::OpenFolder => {
                        if self.refuse() {
                            Task::none()
                        } else {
                            self.notice = None;
                            self.opener.open_folder().map(Message::Opener)
                        }
                    }
                    // The mode can change between drawing the menu and a click on it.
                    menu::Message::NewProject => match self.mode {
                        Mode::Project(_) => self.ask(Pending::NewProject),
                        Mode::Folder(_) => Task::none(),
                    },
                    menu::Message::CloseFolder => match self.mode {
                        Mode::Folder(_) => self.ask(Pending::CloseFolder),
                        Mode::Project(_) => Task::none(),
                    },
                    menu::Message::SaveProject => {
                        if self.refuse() {
                            Task::none()
                        } else if let Mode::Project(state) = &mut self.mode {
                            self.notice = None;
                            state
                                .save(
                                    project::Target::File,
                                    self.document.content(),
                                    self.uniforms.uniforms().clone(),
                                    self.uniforms.clock(),
                                )
                                .map(Message::Project)
                        } else {
                            Task::none()
                        }
                    }
                    menu::Message::SaveProjectAs => {
                        if self.refuse() {
                            Task::none()
                        } else if let Mode::Project(state) = &mut self.mode {
                            self.notice = None;
                            state
                                .save(
                                    project::Target::Picked,
                                    self.document.content(),
                                    self.uniforms.uniforms().clone(),
                                    self.uniforms.clock(),
                                )
                                .map(Message::Project)
                        } else {
                            Task::none()
                        }
                    }
                };
                Task::batch([operation::focus(EDITOR), task])
            }
            Message::Settings(message) => {
                let Some(Modal::Settings(state)) = &mut self.modal else {
                    return Task::none();
                };
                let action = state.update(message, &mut self.settings);
                let task = action.task.map(Message::Settings);

                match action.instruction {
                    Some(settings::Instruction::Changed) => {
                        Task::batch([task, self.settings_changed(now)])
                    }
                    Some(settings::Instruction::Previewed) => Task::batch([
                        task,
                        self.document
                            .apply(&self.settings, now)
                            .map(Message::Document),
                    ]),
                    Some(settings::Instruction::Close) => {
                        self.modal = None;
                        Task::batch([task, operation::focus(EDITOR)])
                    }
                    None => task,
                }
            }
            Message::FolderSettings {
                session,
                handle,
                result,
            } => {
                if session != self.sessions {
                    return Task::none();
                }
                self.opening_folder = false;

                let settings = match result {
                    Ok(json) => {
                        core::folder::Settings::from_json(&json).map_err(|error| error.to_string())
                    }
                    Err(folder::Error::Missing) => Ok(core::folder::Settings::default()),
                    Err(error) => Err(error.to_string()),
                };
                let locked = settings.is_err();
                let settings = settings.unwrap_or_else(|error| {
                    self.notice = Some(format!(
                        "{} can't be read ({error}), so bulin keeps it as it is.",
                        core::folder::SETTINGS
                    ));
                    core::folder::Settings::default()
                });

                // The analyzer starts before the folder queues its first writes, so their changes
                // reach it. Until the scan opens the main file, no file is open.
                let events = self.restart(analyzer::Workspace::Folder(handle.clone()));
                self.document.close(&mut self.analyzer, &self.settings);
                self.uniforms = uniforms::State::new(settings.uniforms.clone(), settings.clock);
                let (state, task) = folder::State::new(handle, self.sessions, settings, locked);
                self.mode = Mode::Folder(Box::new(state));
                self.program_changed();
                Task::batch([events, task.map(Message::Folder)])
            }
            // A question already open decides first.
            Message::CloseRequested => self.ask(Pending::Quit),
            Message::Analyzer(generation, event) => {
                // The client asserts an event is its own, and an event doesn't say whose it is.
                if generation != self.analyzer.generation() {
                    return Task::none();
                }
                let action = self.document.lsp(&mut self.analyzer, event);
                self.document_updated(action)
            }
            Message::KeyPressed {
                key,
                physical,
                modifiers,
            } => {
                let command = settings::keymap::chord(&key, physical, modifiers)
                    .and_then(|chord| self.settings.keybindings.command(&chord));
                // The editor already ran its own commands' chords.
                match command {
                    Some(core::settings::Command::ToggleInlayHints) => {
                        self.settings.editor.inlay_hints = !self.settings.editor.inlay_hints;
                    }
                    Some(core::settings::Command::ToggleWhitespace) => {
                        self.settings.editor.render_whitespace =
                            !self.settings.editor.render_whitespace;
                    }
                    _ => return Task::none(),
                }
                self.settings_changed(now)
            }
            Message::SettingsSaved(result) => {
                let task = self.settings_writer.saved(&result, &self.settings);
                if let Err(error) = result {
                    self.notice = Some(if let settings::storage::Error::BackUp(error) = error {
                        format!("Could not back up the settings: {error}")
                    } else {
                        format!("Could not save the settings: {error}")
                    });
                }
                task.map(Message::SettingsSaved)
            }
        }
    }

    /// Acts on what a change to the document asks for, returning its task.
    fn document_updated(
        &mut self,
        action: Action<document::Instruction, document::Message>,
    ) -> Task<Message> {
        let task = action.task.map(Message::Document);
        match action.instruction {
            Some(document::Instruction::Changed) => self.program_changed(),
            Some(document::Instruction::FileSaved(result)) => {
                // Only a Save answered at a prompt waits for the file; a failed or
                // cancelled save leaves what waits undone.
                if let Some(drain) = self
                    .draining
                    .take_if(|drain| matches!(drain.step, Step::File))
                    && result.is_ok()
                {
                    let next = self.save_from(drain.then, Step::Project);
                    return Task::batch([task, next]);
                }
            }
            None => {}
        }
        task
    }

    /// Saves the document, unless the app is busy or a folder has no file open.
    fn save(&mut self) -> Task<Message> {
        // A document dialog answering after a project switch would land in the new project.
        if self.refuse() {
            return Task::none();
        }
        // Only folder files save in a folder: the placeholder before the main file opens
        // has nowhere to go.
        if matches!(self.mode, Mode::Folder(_))
            && !matches!(self.document.location(), document::Location::Folder(_))
        {
            return Task::none();
        }
        let action = self.document.save();
        let task = action.task.map(Message::Document);
        if let Some(document::Save { path, text, base }) = action.instruction
            && let Mode::Folder(state) = &mut self.mode
        {
            match state.save(path, text, base) {
                Ok(save) => return Task::batch([task, save.map(Message::Folder)]),
                Err(reason) => self.notice = Some(reason),
            }
        }
        task
    }

    /// Does what `answer` says to the open question, if there is one.
    fn answer(&mut self, answer: Answer) -> Task<Message> {
        let Some(prompt) = self.prompt.take() else {
            return Task::none();
        };
        let task = match (prompt, answer) {
            (Prompt::Unsaved { then }, Answer::Save) => match &mut self.mode {
                Mode::Folder(state) => {
                    let action = self.document.save();
                    let mut tasks = vec![action.task.map(Message::Document)];
                    let saved = match action.instruction {
                        Some(document::Save { path, text, base }) => state.save(path, text, base),
                        None => Ok(Task::none()),
                    };
                    match saved {
                        Ok(save) => {
                            tasks.push(save.map(Message::Folder));
                            if then.leaves() {
                                tasks.push(
                                    state
                                        .leave(self.uniforms.uniforms(), self.uniforms.clock())
                                        .map(Message::Folder),
                                );
                            }
                            self.draining = Some(Drain {
                                then,
                                step: Step::Queue,
                            });
                            tasks.push(self.drain());
                        }
                        Err(reason) => self.notice = Some(reason),
                    }
                    Task::batch(tasks)
                }
                Mode::Project(_) => self.save_from(then, Step::File),
            },
            (Prompt::Unsaved { then }, Answer::Discard) => self.start(then),
            (
                Prompt::Unsaved { .. },
                Answer::Cancel
                | Answer::Reload
                | Answer::KeepMine
                | Answer::Overwrite
                | Answer::Delete,
            ) => Task::none(),
            (
                Prompt::ChangedOnDisk { path, .. } | Prompt::Conflict { path, .. },
                Answer::Reload,
            ) => {
                if let Mode::Folder(state) = &mut self.mode {
                    state.reload(&path, &mut self.document, &mut self.analyzer);
                }
                Task::none()
            }
            // Cancel is the choice that loses nothing.
            (Prompt::ChangedOnDisk { path, .. }, Answer::KeepMine | Answer::Cancel) => {
                if let Mode::Folder(state) = &mut self.mode {
                    state.keep(&path, &mut self.document);
                }
                Task::none()
            }
            (
                Prompt::ChangedOnDisk { .. },
                Answer::Save | Answer::Discard | Answer::Overwrite | Answer::Delete,
            ) => Task::none(),
            // What the editor holds now, typed after the question too.
            (Prompt::Conflict { path, .. }, Answer::Overwrite) => match &mut self.mode {
                Mode::Folder(state) => {
                    // The user has seen what storage holds, so it isn't asked about again.
                    state.keep(&path, &mut self.document);
                    state
                        .overwrite(path, self.document.content())
                        .map(Message::Folder)
                }
                Mode::Project(_) => Task::none(),
            },
            (
                Prompt::Conflict { .. },
                Answer::Cancel | Answer::Save | Answer::Discard | Answer::KeepMine | Answer::Delete,
            ) => Task::none(),
            (Prompt::Delete { path }, Answer::Delete) => match &mut self.mode {
                Mode::Folder(state) => state.delete(path).map(Message::Folder),
                Mode::Project(_) => Task::none(),
            },
            (
                Prompt::Delete { .. },
                Answer::Cancel
                | Answer::Save
                | Answer::Discard
                | Answer::Reload
                | Answer::KeepMine
                | Answer::Overwrite,
            ) => Task::none(),
        };

        // The document is checked against what changed on disk while the user answered.
        let Mode::Folder(state) = &mut self.mode else {
            return task;
        };
        let action = state.release(&mut self.document, &mut self.analyzer);
        match action.instruction {
            Some(folder::Instruction::Ask(prompt)) => self.raise(prompt),
            Some(folder::Instruction::ProgramChanged) => self.program_changed(),
            Some(folder::Instruction::Failed(reason)) => {
                self.notice = Some(reason);
                self.draining = None;
            }
            None => {}
        }
        Task::batch([task, action.task.map(Message::Folder)])
    }

    /// Starts the scratch analyzer when leaving a folder for a project, returning its events.
    pub(super) fn leave(&mut self) -> Task<Message> {
        match self.mode {
            Mode::Folder(_) => self.restart(analyzer::Workspace::Scratch),
            Mode::Project(_) => Task::none(),
        }
    }

    /// Restarts the analyzer on `workspace`, returning its events. The document leaves the old
    /// server first, since an editor can't open on a new client while open on another.
    fn restart(&mut self, workspace: analyzer::Workspace) -> Task<Message> {
        self.document.detach(&mut self.analyzer);
        let events = self.analyzer.restart(workspace);
        let generation = self.analyzer.generation();
        let (events, handle) = Task::run(events, Message::Analyzer.with(generation)).abortable();
        self.analyzer_events = handle.abort_on_drop();
        events
    }

    /// Makes the editor follow the settings and saves them.
    fn settings_changed(&mut self, now: Instant) -> Task<Message> {
        Task::batch([
            self.document
                .apply(&self.settings, now)
                .map(Message::Document),
            self.settings_writer
                .save(&self.settings)
                .map(Message::SettingsSaved),
        ])
    }

    /// Shows the current program and gives the analyzer its uniforms package.
    pub(super) fn program_changed(&mut self) {
        let time = self.uniforms.time();
        let uniforms = self.uniforms.uniforms();
        match &mut self.mode {
            Mode::Project(state) => {
                let text = self.document.content();
                state.text_edited(&text);
                let program = core::Program::project(text, uniforms.clone(), time);
                self.viewer.load(&program);
            }
            // Until the first scan the folder's files are unknown, and compiling would report
            // the main file missing.
            Mode::Folder(state) if !state.is_scanned() => {
                self.viewer.wait("Loading the folder…".to_owned());
            }
            Mode::Folder(state) => match state.program(uniforms.clone(), time) {
                Some(Ok(program)) => {
                    let read = self.viewer.load(&program);
                    state.compiled(read);
                }
                Some(Err(error)) => self.viewer.fail(error.to_string()),
                None => self
                    .viewer
                    .wait("This folder has no main file. Set one in the explorer.".to_owned()),
            },
        }
        self.analyzer
            .set_uniforms(&core::program::uniforms_package(time, uniforms));
    }

    /// Makes `project`, saved in `file` when it is, what the editor works on.
    pub(super) fn load(&mut self, file: Option<file::Name>, project: core::Project) {
        self.document.open(
            document::Location::Untitled,
            &project.shader,
            &mut self.analyzer,
            &self.settings,
        );
        self.uniforms = uniforms::State::new(project.uniforms, project.clock);
        self.mode = Mode::Project(project::State::new(file, project.shader));
        self.program_changed();
    }
}
