use iced::time::Instant;
use iced::widget::operation;

use super::transition::{Busy, Step};
use super::*;

impl Application {
    pub fn update(&mut self, message: Message, now: Instant) -> Task<Message> {
        let task = self.react(message, now);
        file::warn_on_unload(self.is_dirty());
        task
    }

    /// Applies `message`, the part of [`Application::update`] each message differs in.
    fn react(&mut self, message: Message, now: Instant) -> Task<Message> {
        match message {
            Message::Document(message) => {
                // Replacing the document waits for an answer when something is unsaved.
                if matches!(message, document::Message::NewFile) {
                    return self.ask(Pending::NewFile, now);
                }
                if matches!(message, document::Message::OpenFile) {
                    return self.ask(Pending::OpenFile, now);
                }
                // A document dialog answering after a project switch would land in the new project.
                let file_action = matches!(
                    message,
                    document::Message::SaveFile | document::Message::SaveFileAs
                );
                if file_action && self.refuse() {
                    return Task::none();
                }
                // Only folder files save in a folder: the placeholder before the main file opens
                // has nowhere to go.
                if matches!(message, document::Message::SaveFile)
                    && matches!(self.mode, Mode::Folder(_))
                    && !matches!(self.document.location(), document::Location::Folder(_))
                {
                    return Task::none();
                }
                let action =
                    self.document
                        .update(message, now, running(&mut self.analyzer), &self.settings);
                let task = action.task.map(Message::Document);
                match action.instruction {
                    Some(document::Instruction::Changed) => self.program_changed(),
                    Some(document::Instruction::Save { path, text, base }) => {
                        if let Mode::Folder(state) = &mut self.mode {
                            match state.save(path, text, base) {
                                Ok(save) => {
                                    return Task::batch([task, save.map(Message::Folder)]);
                                }
                                Err(reason) => self.notice = Some(reason),
                            }
                        }
                    }
                    Some(document::Instruction::FileSaved(result)) => {
                        // Only a Save answered at a prompt waits for the file; a failed or
                        // cancelled save leaves what waits undone.
                        if let Some(drain) = self
                            .draining
                            .take_if(|drain| matches!(drain.step, Step::File))
                            && result.is_ok()
                        {
                            let next = self.save_from(drain.then, Step::Project, now);
                            return Task::batch([task, next]);
                        }
                    }
                    None => {}
                }
                task
            }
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
                            Mode::Project { dirty, .. } => *dirty = true,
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
                            Mode::Project { dirty, .. } => {
                                *dirty = true;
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
            Message::Folder(message) => {
                let Mode::Folder(state) = &mut self.mode else {
                    return Task::none();
                };
                let action = state.update(
                    message,
                    now,
                    &mut self.document,
                    running(&mut self.analyzer),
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
                Task::batch([task, self.drain(now)])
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
                Task::batch([task, self.ask(then, now)])
            }
            Message::Prompt(answer) => {
                let Some(prompt) = self.prompt.take() else {
                    return Task::none();
                };
                let task = match (prompt, answer) {
                    (Prompt::Unsaved { then }, Answer::Save) => match &mut self.mode {
                        Mode::Folder(state) => {
                            // Straight to the document: the prompt would refuse its save.
                            let action = self.document.update(
                                document::Message::SaveFile,
                                now,
                                running(&mut self.analyzer),
                                &self.settings,
                            );
                            let mut tasks = vec![action.task.map(Message::Document)];
                            let saved = match action.instruction {
                                Some(document::Instruction::Save { path, text, base }) => {
                                    state.save(path, text, base)
                                }
                                Some(
                                    document::Instruction::Changed
                                    | document::Instruction::FileSaved(_),
                                )
                                | None => Ok(Task::none()),
                            };
                            match saved {
                                Ok(save) => {
                                    tasks.push(save.map(Message::Folder));
                                    if then.leaves() {
                                        tasks.push(
                                            state
                                                .leave(
                                                    self.uniforms.uniforms(),
                                                    self.uniforms.clock(),
                                                )
                                                .map(Message::Folder),
                                        );
                                    }
                                    self.draining = Some(Drain {
                                        then,
                                        step: Step::Queue,
                                    });
                                    tasks.push(self.drain(now));
                                }
                                Err(reason) => self.notice = Some(reason),
                            }
                            Task::batch(tasks)
                        }
                        Mode::Project { .. } => self.save_from(then, Step::File, now),
                    },
                    (Prompt::Unsaved { then }, Answer::Discard) => self.start(then, now),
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
                            state.reload(&path, &mut self.document, running(&mut self.analyzer));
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
                        Mode::Project { .. } => Task::none(),
                    },
                    (
                        Prompt::Conflict { .. },
                        Answer::Cancel
                        | Answer::Save
                        | Answer::Discard
                        | Answer::KeepMine
                        | Answer::Delete,
                    ) => Task::none(),
                    (Prompt::Delete { path }, Answer::Delete) => match &mut self.mode {
                        Mode::Folder(state) => state.delete(path).map(Message::Folder),
                        Mode::Project { .. } => Task::none(),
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
                let action = state.release(&mut self.document, running(&mut self.analyzer));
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
            Message::ShowMenu => {
                self.modal = Some(Modal::Menu);
                // The editor would otherwise keep taking keys behind the modal.
                iced::advanced::widget::operate(
                    iced::advanced::widget::operation::focusable::unfocus(),
                )
            }
            Message::CloseModal => match self.modal.take() {
                Some(_) => operation::focus(EDITOR),
                None => Task::none(),
            },
            Message::Escape => match self.busy() {
                Some(Busy::Prompt) => self.react(Message::Prompt(Answer::Cancel), now),
                Some(Busy::Dialog) if self.opener.is_busy() => {
                    self.opener.close();
                    Task::none()
                }
                Some(Busy::Dialog | Busy::Draining) | None => self.react(Message::CloseModal, now),
            },
            Message::Menu(message) => {
                self.modal = None;
                let message = match message {
                    menu::Message::Settings => {
                        self.modal = Some(Modal::Settings(settings::State::new()));
                        return Task::none();
                    }
                    // The find bar takes focus as it opens.
                    menu::Message::Find => {
                        return self.react(
                            Message::Document(document::Message::Editor(
                                matcha_iced::Event::OpenFind,
                            )),
                            now,
                        );
                    }
                    menu::Message::Replace => {
                        return self.react(
                            Message::Document(document::Message::Editor(
                                matcha_iced::Event::OpenReplace,
                            )),
                            now,
                        );
                    }
                    menu::Message::OpenFile => Message::Document(document::Message::OpenFile),
                    menu::Message::NewFile => Message::Document(document::Message::NewFile),
                    menu::Message::SaveFile => Message::Document(document::Message::SaveFile),
                    menu::Message::SaveFileAs => Message::Document(document::Message::SaveFileAs),
                    menu::Message::Undo => Message::Document(document::Message::Undo),
                    menu::Message::Redo => Message::Document(document::Message::Redo),
                    menu::Message::OpenProject => Message::OpenProject,
                    menu::Message::NewProject => Message::NewProject,
                    menu::Message::SaveProject => Message::SaveProject,
                    menu::Message::SaveProjectAs => Message::SaveProjectAs,
                    menu::Message::OpenFolder => Message::OpenFolder,
                    menu::Message::CloseFolder => Message::CloseFolder,
                };
                Task::batch([operation::focus(EDITOR), self.react(message, now)])
            }
            Message::Settings(message) => {
                let Some(Modal::Settings(state)) = &mut self.modal else {
                    return Task::none();
                };
                let action = state.update(message, &mut self.settings);
                let task = action.task.map(Message::Settings);

                match action.instruction {
                    Some(settings::Instruction::Changed) => Task::batch([
                        task,
                        self.document
                            .apply(&self.settings, now)
                            .map(Message::Document),
                        self.settings_changed(),
                    ]),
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
            // What is unsaved is asked about once the user picked something to open.
            Message::OpenProject | Message::OpenFolder => {
                if self.refuse() {
                    return Task::none();
                }
                self.notice = None;
                let task = if matches!(message, Message::OpenFolder) {
                    self.opener.open_folder()
                } else {
                    self.opener.open_project()
                };
                task.map(Message::Opener)
            }
            Message::CloseFolder => {
                if !matches!(self.mode, Mode::Folder(_)) {
                    return Task::none();
                }
                self.ask(Pending::CloseFolder, now)
            }
            Message::FolderSettings {
                session,
                handle,
                result,
            } => {
                if session != self.sessions {
                    return Task::none();
                }
                self.is_loading = false;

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
                // reach it. The scan opens the main file and attaches it then.
                let events = self.restart(analyzer::Workspace::Folder(handle.clone()));
                self.document = document::State::new("", &self.settings);
                self.uniforms = uniforms::State::new(settings.uniforms.clone(), settings.clock);
                let (state, task) = folder::State::new(handle, self.sessions, settings, locked);
                self.mode = Mode::Folder(Box::new(state));
                self.program_changed();
                Task::batch([events, task.map(Message::Folder)])
            }
            Message::NewProject => {
                if !matches!(self.mode, Mode::Project { .. }) {
                    return Task::none();
                }
                self.ask(Pending::NewProject, now)
            }
            Message::SaveProject => {
                if self.refuse() {
                    return Task::none();
                }
                let Mode::Project { file, .. } = &self.mode else {
                    return Task::none();
                };
                let file = file.clone();
                self.save_project(file)
            }
            Message::SaveProjectAs => {
                if self.refuse() || !matches!(self.mode, Mode::Project { .. }) {
                    return Task::none();
                }
                self.save_project(None)
            }
            Message::ProjectSaved(result) => {
                self.is_loading = false;

                let saved = match result {
                    Ok((name, shader, uniforms)) => {
                        if let Mode::Project { file, dirty, text } = &mut self.mode {
                            *file = Some(name);
                            *text = shader;
                            // Uniforms edited while the dialog was open aren't saved.
                            if *self.uniforms.uniforms() == uniforms {
                                *dirty = false;
                            }
                        }
                        true
                    }
                    Err(file::Error::DialogClosed) => false,
                    Err(error) => {
                        self.notice = Some(format!("Could not save the project: {error}"));
                        false
                    }
                };

                // Only a Save answered at a prompt waits for the project; a failed or cancelled
                // save leaves what waits undone.
                match self
                    .draining
                    .take_if(|drain| matches!(drain.step, Step::Project))
                {
                    Some(drain) if saved => self.start(drain.then, now),
                    Some(_) | None => Task::none(),
                }
            }
            // A question already open decides first.
            Message::CloseRequested => self.ask(Pending::Quit, now),
            Message::Analyzer(generation, event) => {
                // The client asserts an event is its own, and an event doesn't say whose it is.
                if generation != self.generation {
                    return Task::none();
                }
                let action = self.document.lsp(running(&mut self.analyzer), event);
                match action.instruction {
                    Some(document::Instruction::Changed) => self.program_changed(),
                    Some(document::Instruction::Save { .. })
                    | Some(document::Instruction::FileSaved(_))
                    | None => {}
                }
                action.task.map(Message::Document)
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

                Task::batch([
                    self.document
                        .apply(&self.settings, now)
                        .map(Message::Document),
                    self.settings_changed(),
                ])
            }
            Message::SettingsSaved(result) => {
                self.saving_settings = false;
                if let Err(error) = result {
                    self.notice = Some(format!("Could not save the settings: {error}"));
                }

                if self.settings_stale {
                    self.settings_stale = false;
                    self.settings_changed()
                } else {
                    Task::none()
                }
            }
        }
    }

    /// Writes the settings, or has them written again once the write in progress ends.
    fn settings_changed(&mut self) -> Task<Message> {
        if self.saving_settings {
            self.settings_stale = true;
            return Task::none();
        }

        if self.settings_unreadable {
            if let Err(error) = settings::storage::back_up() {
                self.notice = Some(format!("Could not back up the settings: {error}"));
                return Task::none();
            }
            self.settings_unreadable = false;
        }

        self.saving_settings = true;
        Task::perform(
            settings::storage::save(self.settings.clone()),
            Message::SettingsSaved,
        )
    }

    /// Saves the project to `file`, or where the user says.
    pub(super) fn save_project(&mut self, file: Option<file::Name>) -> Task<Message> {
        self.is_loading = true;
        self.notice = None;
        let shader = self.document.content();
        let uniforms = self.uniforms.uniforms().clone();
        let json =
            core::Project::new(shader.clone(), uniforms.clone(), self.uniforms.clock()).to_json();

        Task::perform(
            async move {
                let name = file::save_project(file, json).await?;
                Ok((name, shader, uniforms))
            },
            Message::ProjectSaved,
        )
    }

    /// Starts the scratch analyzer when leaving a folder for a project, returning its events.
    pub(super) fn leave(&mut self) -> Task<Message> {
        match self.mode {
            Mode::Folder(_) => self.restart(analyzer::Workspace::Scratch),
            Mode::Project { .. } => Task::none(),
        }
    }

    /// Replaces the analyzer with one on `workspace`, numbered by the next session. The document
    /// leaves the old one first, since an editor can't open on a new client while open on another.
    /// Returns the new analyzer's events.
    fn restart(&mut self, workspace: analyzer::Workspace) -> Task<Message> {
        self.document.detach(running(&mut self.analyzer));
        self.analyzer = None;

        self.sessions += 1;
        self.generation = self.sessions;
        let (analyzer, events) = analyzer::Analyzer::start(workspace);
        self.analyzer = Some(analyzer);
        let (events, handle) =
            Task::run(events, Message::Analyzer.with(self.generation)).abortable();
        self.analyzer_events = handle.abort_on_drop();
        events
    }

    /// Shows the current program and gives the analyzer its uniforms package.
    pub(super) fn program_changed(&mut self) {
        let time = self.uniforms.time();
        let uniforms = self.uniforms.uniforms();
        match &mut self.mode {
            Mode::Project { .. } => {
                let program =
                    core::Program::project(self.document.content(), uniforms.clone(), time);
                self.viewer.load(&program);
            }
            // Until the first scan the folder's files are unknown, and compiling would report
            // the main file missing.
            Mode::Folder(state) if !state.is_scanned() => {
                self.viewer.fail("Loading the folder…".to_owned());
            }
            Mode::Folder(state) => match state.program(uniforms.clone(), time) {
                Some(Ok(program)) => {
                    let read = self.viewer.load(&program);
                    state.compiled(read);
                }
                Some(Err(error)) => self.viewer.fail(error.to_string()),
                None => self
                    .viewer
                    .fail("This folder has no main file. Set one in the explorer.".to_owned()),
            },
        }
        running(&mut self.analyzer).set_uniforms(&core::program::uniforms_package(time, uniforms));
    }

    /// Makes `project`, saved in `file` when it is, what the editor works on.
    pub(super) fn load(&mut self, file: Option<file::Name>, project: core::Project) {
        self.document.detach(running(&mut self.analyzer));
        self.document = document::State::new(&project.shader, &self.settings);
        self.document.attach(running(&mut self.analyzer));
        self.uniforms = uniforms::State::new(project.uniforms, project.clock);
        self.mode = Mode::Project {
            file,
            dirty: false,
            text: project.shader,
        };
        self.program_changed();
    }
}
