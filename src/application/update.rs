use iced::advanced::widget::operate;
use iced::advanced::widget::operation::focusable;
use iced::time::Instant;

use super::transition::{Busy, Step};
use super::*;
use crate::action::Action;
use crate::palette::{self, Pick, Search};

impl Application {
    pub fn update(&mut self, message: Message, now: Instant) -> Task<Message> {
        let task = self.handle(message, now);

        // While the key is held the preview follows the user from tab to tab.
        let previewed = self
            .documents
            .active()
            .filter(|_| self.is_previewing_tab)
            .map(|(id, document)| (id, document.content()));
        if previewed != self.previewed {
            self.previewed = previewed;
            self.program_changed();
        }

        // Documents open and close in many places, so their tabs follow in one.
        self.layout.follow(self.documents.tabs());
        // The cursor moves in many ways too, and jumps show in where it ends up.
        self.documents.track();
        let reveal = match self.documents.take_revealed() {
            Some(id) => self.layout.show(layout::Tab::Document(id)),
            None => Task::none(),
        };

        let read = self.read_tabs();
        let place = self.place();
        let is_open = match &self.mode {
            Mode::Folder(state) => state.is_scanned(),
            Mode::Project(_) => true,
        };
        // Until its tabs are back, they are remembered as they were.
        let arrangement = (place.is_some() && is_open && self.restoring.is_none())
            .then(|| self.layout.arrangement(|id| self.documents.tab(id)));
        let remember = self.recent.follow(place, arrangement);
        Task::batch([
            task,
            reveal.map(Message::Layout),
            read,
            remember.map(Message::Recent),
        ])
    }

    /// Has the documents follow what the user did to the tabs.
    pub(super) fn arranged(
        &mut self,
        action: Action<layout::Instruction, layout::Message>,
    ) -> Task<Message> {
        let task = action.task.map(Message::Layout);
        match action.instruction {
            Some(layout::Instruction::Used(id)) => {
                self.documents.used(id);
                task
            }
            Some(layout::Instruction::Selected(id)) => {
                self.documents.used(id);
                Task::batch([task, self.focus_document()])
            }
            Some(layout::Instruction::Keep(id)) => {
                self.documents.keep(id);
                self.documents.used(id);
                Task::batch([task, self.focus_document()])
            }
            Some(layout::Instruction::Close(id)) => {
                Task::batch([task, self.ask(Pending::CloseTab(id))])
            }
            Some(layout::Instruction::SetMain(id)) => {
                self.documents.set_main(id, &mut self.analyzer);
                self.program_changed();
                task
            }
            Some(layout::Instruction::SidebarCollapsed) => {
                let was_in_explorer = match &mut self.mode {
                    Mode::Folder(state) => {
                        let was_in_explorer = state.is_in_explorer();
                        state.hide_explorer();
                        was_in_explorer
                    }
                    Mode::Project(_) => false,
                };
                if was_in_explorer {
                    Task::batch([task, self.focus_document()])
                } else {
                    task
                }
            }
            None => task,
        }
    }

    pub(super) fn handle(&mut self, message: Message, now: Instant) -> Task<Message> {
        match message {
            Message::Documents(message) => {
                let action =
                    self.documents
                        .update(message, now, &mut self.analyzer, &self.settings);
                self.document_updated(action)
            }
            Message::Save => self.save(),
            Message::Uniforms(message) => {
                let action = self.uniforms.update(message);
                self.uniforms_updated(action, now)
            }
            Message::Layout(message) => {
                let action = self.layout.update(message);
                self.arranged(action)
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
                    state.update(message, &self.documents.shader(), self.uniforms.uniforms());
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
                    &mut self.documents,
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
                    Some(folder::opener::Instruction::Missing(place)) => {
                        self.notice = Some(format!("{} doesn't exist any more.", place.label()));
                        let forget = self.recent.change(recent::Change::Missing(place));
                        return Task::batch([task, forget.map(Message::Recent)]);
                    }
                    #[cfg(target_arch = "wasm32")]
                    Some(folder::opener::Instruction::Listed(places)) => {
                        let list = self.recent.change(recent::Change::Listed(places));
                        return Task::batch([task, list.map(Message::Recent)]);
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
            Message::Recent(message) => self.recent.update(message).map(Message::Recent),
            Message::TabsRead(place, files) => self.restore_tabs(&place, files),
            Message::Prompt(answer) => self.answer(answer),

            Message::DismissNotice => {
                self.notice = None;
                Task::none()
            }
            Message::CloseModal => match self.modal.take() {
                Some(_) => self.focus_document(),
                None => Task::none(),
            },
            Message::Escape => match self.busy() {
                Some(Busy::Prompt) => self.answer(Answer::Cancel),
                Some(Busy::Dialog) if self.opener.is_busy() => {
                    self.opener.close();
                    Task::none()
                }
                Some(Busy::Dialog | Busy::Draining) | None => match self.modal.take() {
                    Some(_) => self.focus_document(),
                    None => Task::none(),
                },
            },
            Message::Menu(message) => {
                let was_active = self.menu.is_active();
                let message = match message {
                    // The bar waits while something else is in front.
                    menu::Message::AltReleased if !was_active && self.is_covered() => {
                        menu::Message::AltUsed
                    }
                    menu::Message::Pressed(chord)
                        if self.settings.keybindings.command(&chord)
                            == Some(core::settings::Command::FocusMenuBar) =>
                    {
                        menu::Message::Close
                    }
                    message => message,
                };
                let picked = {
                    let mut menu = std::mem::take(&mut self.menu);
                    let picked = menu.update(message, |title| self.entries(title));
                    self.menu = menu;
                    picked
                };
                let Some(picked) = picked else {
                    return if self.menu.is_active() && !was_active {
                        // The editor would otherwise keep taking keys behind the menu.
                        operate(focusable::unfocus())
                    } else {
                        Task::none()
                    };
                };
                let task = match picked {
                    // The menus keep these to themselves.
                    menu::Message::Show(_)
                    | menu::Message::Back
                    | menu::Message::Entered(..)
                    | menu::Message::MouseMoved
                    | menu::Message::Pressed(_)
                    | menu::Message::AltPressed
                    | menu::Message::AltReleased
                    | menu::Message::AltUsed => return Task::none(),
                    // A press that closes the menu may have focused something else.
                    menu::Message::Close => {
                        if let Mode::Folder(state) = &self.mode
                            && state.is_explorer_focused()
                        {
                            return Task::none();
                        }
                        let mut focus = Some(self.documents.focus());
                        return operate(focusable::count()).then(move |count| {
                            match count.focused {
                                Some(_) => Task::none(),
                                None => focus.take().unwrap_or_else(Task::none),
                            }
                        });
                    }
                    menu::Message::ToggleExplorer => self.toggle_explorer(),
                    menu::Message::ShowActions => return self.open_palette(Search::Actions),
                    menu::Message::GoToFile => return self.open_palette(Search::Files),
                    menu::Message::ToggleInlayHints => {
                        self.settings.editor.inlay_hints = !self.settings.editor.inlay_hints;
                        self.settings_changed(now)
                    }
                    menu::Message::ToggleWhitespace => {
                        self.settings.editor.render_whitespace =
                            !self.settings.editor.render_whitespace;
                        self.settings_changed(now)
                    }
                    menu::Message::ToggleMinimap => {
                        self.settings.editor.minimap = !self.settings.editor.minimap;
                        self.settings_changed(now)
                    }
                    menu::Message::CloseTab => {
                        let action = self.layout.close_shown();
                        self.arranged(action)
                    }
                    menu::Message::NextTab => {
                        self.blur_explorer();
                        let action = self.layout.turn(1);
                        self.arranged(action)
                    }
                    menu::Message::PreviousTab => {
                        self.blur_explorer();
                        let action = self.layout.turn(-1);
                        self.arranged(action)
                    }
                    menu::Message::MoveTabRight => {
                        let action = self.layout.send(layout::Side::Right);
                        self.arranged(action)
                    }
                    menu::Message::MoveTabLeft => {
                        let action = self.layout.send(layout::Side::Left);
                        self.arranged(action)
                    }
                    menu::Message::GoBack => self.go(-1),
                    menu::Message::GoForward => self.go(1),
                    menu::Message::ShowPreview => {
                        self.layout.show(layout::Tab::Preview).map(Message::Layout)
                    }
                    menu::Message::ShowUniforms => {
                        self.layout.show(layout::Tab::Uniforms).map(Message::Layout)
                    }
                    menu::Message::ShowMain => match &mut self.mode {
                        Mode::Project(_) => {
                            self.documents.reveal_main();
                            Task::none()
                        }
                        Mode::Folder(state) => state
                            .show_main(&mut self.documents, &mut self.analyzer, &self.settings)
                            .map(Message::Folder),
                    },
                    menu::Message::SetMain => {
                        let Some((id, document)) = self.documents.active() else {
                            return Task::none();
                        };
                        let task = match &mut self.mode {
                            Mode::Project(_) => {
                                self.documents.set_main(id, &mut self.analyzer);
                                self.program_changed();
                                Task::none()
                            }
                            Mode::Folder(state) => {
                                let Some(path) = document.path().cloned() else {
                                    return Task::none();
                                };
                                let action = state.set_main(path, &mut self.notice);
                                if let Some(folder::Instruction::ProgramChanged) =
                                    action.instruction
                                {
                                    self.program_changed();
                                }
                                action.task.map(Message::Folder)
                            }
                        };
                        Task::batch([self.focus_document(), task])
                    }
                    menu::Message::Settings => {
                        self.modal = Some(Modal::Settings(settings::State::new()));
                        return Task::none();
                    }
                    // The find bar takes focus as it opens.
                    menu::Message::Find => {
                        let action = self
                            .documents
                            .with_active(|document| document.find(now, &mut self.analyzer));
                        return self.document_updated(action);
                    }
                    menu::Message::Replace => {
                        let action = self
                            .documents
                            .with_active(|document| document.replace(now, &mut self.analyzer));
                        return self.document_updated(action);
                    }
                    menu::Message::Undo => {
                        let action = self
                            .documents
                            .with_active(|document| document.undo(now, &mut self.analyzer));
                        self.document_updated(action)
                    }
                    menu::Message::Redo => {
                        let action = self
                            .documents
                            .with_active(|document| document.redo(now, &mut self.analyzer));
                        self.document_updated(action)
                    }
                    // A folder opens its files from the explorer.
                    menu::Message::OpenFile | menu::Message::NewFile
                        if self.refuse() || matches!(self.mode, Mode::Folder(_)) =>
                    {
                        Task::none()
                    }
                    menu::Message::OpenFile => self.documents.open_file().map(Message::Documents),
                    menu::Message::NewFile => {
                        self.documents.new_file(&mut self.analyzer, &self.settings);
                        Task::none()
                    }
                    menu::Message::SaveFile => self.save(),
                    menu::Message::SaveFileAs => {
                        // Its dialog answering after a project switch would land in the new
                        // project.
                        if self.refuse() {
                            Task::none()
                        } else {
                            self.documents.save_as().map(Message::Documents)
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
                    menu::Message::OpenRecent(place) => {
                        if self.refuse() || self.recent.is_current(&place) {
                            Task::none()
                        } else {
                            self.notice = None;
                            self.opener.open_recent(place).map(Message::Opener)
                        }
                    }
                    menu::Message::ClearRecent => self
                        .recent
                        .change(recent::Change::Cleared)
                        .map(Message::Recent),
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
                                    self.documents.shader(),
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
                                    self.documents.shader(),
                                    self.uniforms.uniforms().clone(),
                                    self.uniforms.clock(),
                                )
                                .map(Message::Project)
                        } else {
                            Task::none()
                        }
                    }
                };
                Task::batch([self.focus_document(), task])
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
                        self.documents
                            .apply(&self.settings, now)
                            .map(Message::Documents),
                    ]),
                    Some(settings::Instruction::Close) => {
                        self.modal = None;
                        Task::batch([task, self.focus_document()])
                    }
                    None => task,
                }
            }
            Message::Palette(message) => {
                let Some(Modal::Palette(state)) = &mut self.modal else {
                    return Task::none();
                };
                let action = state.update(message);
                let task = action.task.map(Message::Palette);
                match action.instruction {
                    Some(palette::Instruction::Pick(entry)) => {
                        self.modal = None;
                        let remember = match entry.pick {
                            Pick::Document(_) | Pick::File(_) => Task::none(),
                            Pick::Command(_)
                            | Pick::Menu(_)
                            | Pick::Create(_)
                            | Pick::ToggleTime
                            | Pick::ResetTime
                            | Pick::AddTime => {
                                self.recent.change(recent::Change::Used(entry.label))
                            }
                        };
                        Task::batch([
                            task,
                            remember.map(Message::Recent),
                            self.pick(entry.pick, now),
                        ])
                    }
                    None => task,
                }
            }
            Message::Candidate(message) => {
                let Some(Modal::Candidate(state)) = &mut self.modal else {
                    return Task::none();
                };
                let action = state.update(message, self.uniforms.uniforms());
                let task = action.task.map(Message::Candidate);
                let added = match action.instruction {
                    Some(uniforms::candidate::Instruction::Add(name, value)) => {
                        self.uniforms.add(&name, value)
                    }
                    Some(uniforms::candidate::Instruction::AddTime) => self.uniforms.add_time(),
                    None => return task,
                };
                self.modal = None;
                Task::batch([
                    task,
                    self.focus_document(),
                    self.uniforms_updated(added, now),
                ])
            }
            Message::FilesListed(session, files) => {
                let files = match files {
                    Ok(files) if session == self.sessions => self.files(files),
                    Ok(_) => return Task::none(),
                    Err(error) => {
                        self.notice = Some(format!("Could not list the folder's files: {error}"));
                        return Task::none();
                    }
                };
                match &mut self.modal {
                    Some(Modal::Palette(state)) => state.list(files).map(Message::Palette),
                    Some(Modal::Settings(_) | Modal::Candidate(_)) | None => Task::none(),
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
                self.uniforms = uniforms::State::new(settings.uniforms.clone(), settings.clock);
                let (state, task) = folder::State::new(handle, self.sessions, settings, locked);
                self.mode = Mode::Folder(Box::new(state));
                self.expect_tabs();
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
                let instruction = self.documents.lsp(&mut self.analyzer, event);
                self.document_updated(Action {
                    instruction,
                    task: Task::none(),
                })
            }
            Message::KeyPressed {
                key,
                physical,
                modifiers,
            } => {
                let Some(chord) = settings::keymap::chord(&key, physical, modifiers) else {
                    return Task::none();
                };
                self.menu.key_pressed();
                let first = self.chord.take();
                let is_second = first.is_some();
                let chord = core::settings::Chord {
                    after: first.map(Box::new),
                    ..chord
                };
                let command = self.settings.keybindings.command(&chord);
                if command.is_none() && !self.is_covered() {
                    if is_second {
                        let is_given_up = chord.key
                            == core::settings::chord::Key::Named(
                                core::settings::chord::Named::Escape,
                            );
                        if !is_given_up {
                            self.notice = Some(format!("{} is not a shortcut.", chord.label()));
                        }
                        return self.focus_document();
                    }
                    if self.settings.keybindings.leads(&chord) {
                        self.chord = Some(chord);
                        // The editor would type the second key.
                        return operate(focusable::unfocus());
                    }
                    if let Some(title) = menu::Title::opened_by(&chord) {
                        return self.open_menu(title);
                    }
                }
                match command {
                    // The editor already ran its own commands' chords.
                    Some(command) if !command.is_editor() => {
                        self.run_command(command, is_second, now)
                    }
                    Some(_) if is_second && !self.is_covered() => self.focus_document(),
                    Some(_) | None => Task::none(),
                }
            }
            Message::ChordDropped => {
                self.chord = None;
                Task::none()
            }
            Message::PreviewTabEnded => {
                self.is_previewing_tab = false;
                Task::none()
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
            Message::SystemTheme { is_dark } => {
                self.is_system_dark = is_dark;
                self.documents.set_dark(self.is_dark());
                Task::none()
            }
        }
    }

    /// Gives the editor of the document the user works on the keys.
    pub(super) fn focus_document(&mut self) -> Task<Message> {
        self.blur_explorer();
        self.documents.focus()
    }

    /// Collapses the explorer or brings it back, in a folder.
    fn toggle_explorer(&mut self) -> Task<Message> {
        match self.mode {
            Mode::Folder(_) => {
                let is_collapsed = self.layout.is_sidebar_collapsed();
                let action = self.layout.collapse_sidebar(!is_collapsed);
                self.arranged(action)
            }
            Mode::Project(_) => Task::none(),
        }
    }

    /// Has the explorer leave the keys to something else.
    fn blur_explorer(&mut self) {
        if let Mode::Folder(state) = &mut self.mode {
            state.blur_explorer();
        }
    }

    /// What the menu `title` offers now.
    pub(super) fn entries(&self, title: menu::Title) -> Vec<menu::Entry> {
        let has_main = match &self.mode {
            Mode::Project(_) => true,
            Mode::Folder(state) => state.main().is_some(),
        };
        // Another tab may cover the one the user worked on last.
        let front = self
            .documents
            .active()
            .filter(|(id, _)| self.layout.is_shown(layout::Tab::Document(*id)));
        let is_main_in_front = front.is_some_and(|(id, document)| match &self.mode {
            Mode::Project(_) => self.documents.is_main(id),
            Mode::Folder(state) => state.main().is_some_and(|main| document.is_at(main)),
        });
        let can_set_main = front.is_some_and(|(_, document)| {
            !is_main_in_front
                && match &self.mode {
                    Mode::Project(_) => !document.is_generated(),
                    Mode::Folder(_) => document.path().is_some_and(core::folder::is_shader),
                }
        });
        let work = match self.mode {
            Mode::Project(_) => menu::Work::Project,
            Mode::Folder(_) => menu::Work::Folder {
                is_explorer_shown: !self.layout.is_sidebar_collapsed(),
            },
        };
        menu::entries(
            title,
            work,
            has_main && !is_main_in_front,
            can_set_main,
            &self.documents,
            &self.recent,
            &self.settings,
        )
    }

    /// Opens the menu `title` and gives it the keys.
    fn open_menu(&mut self, title: menu::Title) -> Task<Message> {
        let mut menu = std::mem::take(&mut self.menu);
        menu.open(title, |title| self.entries(title));
        self.menu = menu;
        operate(focusable::unfocus())
    }

    /// Acts on what a change to the uniforms asks for, returning its task.
    pub(super) fn uniforms_updated(
        &mut self,
        action: Action<uniforms::Instruction, uniforms::Message>,
        now: Instant,
    ) -> Task<Message> {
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
            Some(uniforms::Instruction::New) => Task::batch([
                task,
                self.run_command(core::settings::Command::AddUniform, false, now),
            ]),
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

    /// Runs `command`, one of bulin's own. `was_unfocused` says that the editor lost the keys on the
    /// way here, so it gets them back.
    pub(super) fn run_command(
        &mut self,
        command: core::settings::Command,
        was_unfocused: bool,
        now: Instant,
    ) -> Task<Message> {
        match command {
            core::settings::Command::ToggleInlayHints => {
                self.settings.editor.inlay_hints = !self.settings.editor.inlay_hints;
            }
            core::settings::Command::ToggleWhitespace => {
                self.settings.editor.render_whitespace = !self.settings.editor.render_whitespace;
            }
            core::settings::Command::ToggleMinimap => {
                self.settings.editor.minimap = !self.settings.editor.minimap;
            }
            core::settings::Command::ShowActions | core::settings::Command::GoToFile
                if matches!(self.modal, Some(Modal::Palette(_))) || !self.is_covered() =>
            {
                return self.open_palette(if command == core::settings::Command::GoToFile {
                    Search::Files
                } else {
                    Search::Actions
                });
            }
            // Behind a modal or a question the user doesn't look at the tabs.
            _ if self.is_covered() => return Task::none(),
            core::settings::Command::CloseTab => {
                let action = self.layout.close_shown();
                return self.arranged(action);
            }
            core::settings::Command::NextTab => {
                self.blur_explorer();
                let action = self.layout.turn(1);
                return self.arranged(action);
            }
            core::settings::Command::PreviousTab => {
                self.blur_explorer();
                let action = self.layout.turn(-1);
                return self.arranged(action);
            }
            core::settings::Command::MoveTabRight => {
                let action = self.layout.send(layout::Side::Right);
                return self.arranged(action);
            }
            core::settings::Command::MoveTabLeft => {
                let action = self.layout.send(layout::Side::Left);
                return self.arranged(action);
            }
            core::settings::Command::GoBack => return self.go(-1),
            core::settings::Command::GoForward => return self.go(1),
            core::settings::Command::ShowPreview => {
                return self.layout.show(layout::Tab::Preview).map(Message::Layout);
            }
            core::settings::Command::ShowUniforms => {
                return self.layout.show(layout::Tab::Uniforms).map(Message::Layout);
            }
            core::settings::Command::AddUniform => {
                let (state, task) = uniforms::candidate::State::new(self.uniforms.uniforms());
                self.modal = Some(Modal::Candidate(state));
                return task.map(Message::Candidate);
            }
            core::settings::Command::AddComment | core::settings::Command::RemoveComment => {
                // The user may be in the explorer, or have another tab over the document.
                let is_in_explorer = match &self.mode {
                    Mode::Folder(state) => state.is_explorer_focused(),
                    Mode::Project(_) => false,
                };
                let is_shown = self
                    .documents
                    .active()
                    .is_some_and(|(id, _)| self.layout.is_shown(layout::Tab::Document(id)));
                if is_in_explorer || !is_shown {
                    return Task::none();
                }
                let action = self.documents.with_active(|document| {
                    if command == core::settings::Command::AddComment {
                        document.comment(now, &mut self.analyzer)
                    } else {
                        document.uncomment(now, &mut self.analyzer)
                    }
                });
                let task = self.document_updated(action);
                return Task::batch([self.focus_document(), task]);
            }
            core::settings::Command::FindNext | core::settings::Command::FindPrevious => {
                let is_shown = self
                    .documents
                    .active()
                    .is_some_and(|(id, _)| self.layout.is_shown(layout::Tab::Document(id)));
                if !is_shown {
                    return Task::none();
                }
                let is_forward = command == core::settings::Command::FindNext;
                let action = self
                    .documents
                    .with_active(|document| document.step(is_forward, now, &mut self.analyzer));
                let task = self.document_updated(action);
                return if was_unfocused {
                    self.focus_document().chain(task)
                } else {
                    task
                };
            }
            core::settings::Command::PreviewTab => {
                self.is_previewing_tab = true;
                return if was_unfocused {
                    self.focus_document()
                } else {
                    Task::none()
                };
            }
            core::settings::Command::ToggleExplorer => {
                let task = self.toggle_explorer();
                return if was_unfocused {
                    Task::batch([self.focus_document(), task])
                } else {
                    task
                };
            }
            core::settings::Command::FocusExplorer => {
                return match &mut self.mode {
                    Mode::Folder(state) => {
                        let shown = self.layout.collapse_sidebar(false);
                        let focus = state.focus_explorer(&self.documents);
                        let shown = self.arranged(shown);
                        Task::batch([shown, focus.map(Message::Folder)])
                    }
                    Mode::Project(_) if was_unfocused => self.focus_document(),
                    Mode::Project(_) => Task::none(),
                };
            }
            core::settings::Command::FocusMenuBar => {
                self.menu.focus();
                return operate(focusable::unfocus());
            }
            command => {
                if let Some(number) = command.pane() {
                    let Some(action) = self.layout.focus(number) else {
                        return Task::none();
                    };
                    self.blur_explorer();
                    return self.arranged(action);
                }
                // The others are entries of the menus.
                return match menu::find(command, |title| self.entries(title)) {
                    Some(menu::Message::Show(title)) => self.open_menu(title),
                    Some(message) => self.handle(Message::Menu(message), now),
                    None if was_unfocused => self.focus_document(),
                    None => Task::none(),
                };
            }
        }
        let task = self.settings_changed(now);
        if was_unfocused {
            Task::batch([self.focus_document(), task])
        } else {
            task
        }
    }

    /// Acts on what a change to the document asks for, returning its task.
    pub(super) fn document_updated(
        &mut self,
        action: Action<document::Instruction, documents::Message>,
    ) -> Task<Message> {
        let task = action.task.map(Message::Documents);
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
                    let next = self.save_before(drain.then);
                    return Task::batch([task, next]);
                }
            }
            Some(document::Instruction::Show(definition)) => {
                return Task::batch([task, self.show(definition)]);
            }
            None => {}
        }
        task
    }

    /// Shows `definition` in the document or the file it is in. In a project only bulin's own
    /// packages have files besides the open ones, which open read-only.
    pub(super) fn show(&mut self, definition: analyzer::Definition) -> Task<Message> {
        // The user turned to something else while the server looked.
        if self.is_covered() {
            return Task::none();
        }
        match (definition, &mut self.mode) {
            (analyzer::Definition::Open(open), _) => {
                self.documents.jump(open, &mut self.analyzer);
                self.focus_document()
            }
            (analyzer::Definition::File(path, span), Mode::Folder(state)) => state
                .show_span(
                    path,
                    span,
                    &mut self.documents,
                    &mut self.analyzer,
                    &self.settings,
                )
                .map(Message::Folder),
            (analyzer::Definition::File(path, span), Mode::Project(_)) => {
                let package =
                    core::program::uniforms_package(self.uniforms.time(), self.uniforms.uniforms());
                let file = core::folder::generated(&package)
                    .into_iter()
                    .find(|(file, _)| *file == path);
                let Some((_, text)) = file else {
                    self.notice = Some(format!("Could not open {path}: it isn't open any more."));
                    return Task::none();
                };
                self.documents.show_generated(
                    path,
                    &text,
                    &span,
                    &mut self.analyzer,
                    &self.settings,
                );
                self.focus_document()
            }
        }
    }

    /// Goes to where the cursor was `by` jumps on, or back when it is negative.
    fn go(&mut self, by: isize) -> Task<Message> {
        match self.documents.go(by, &mut self.analyzer) {
            Some((path, span)) => self.show(analyzer::Definition::File(path, span)),
            None => self.focus_document(),
        }
    }

    /// Saves the document the user works on, unless the app is busy or none is open.
    fn save(&mut self) -> Task<Message> {
        // A document dialog answering after a project switch would land in the new project.
        if self.refuse() {
            return Task::none();
        }
        let Some((id, _)) = self.documents.active() else {
            return Task::none();
        };
        let action = self.documents.save(id);
        let task = action.task.map(Message::Documents);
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
            (Prompt::Unsaved { then, .. }, Answer::Save) => {
                let lost = self.lost(&then);
                match &mut self.mode {
                    Mode::Folder(state) => {
                        let mut tasks = Vec::new();
                        let mut refused = None;
                        for id in lost {
                            let action = self.documents.save(id);
                            tasks.push(action.task.map(Message::Documents));
                            if let Some(document::Save { path, text, base }) = action.instruction {
                                match state.save(path, text, base) {
                                    Ok(save) => tasks.push(save.map(Message::Folder)),
                                    Err(reason) => refused = Some(reason),
                                }
                            }
                        }
                        if refused.is_some() {
                            self.notice = refused;
                        } else {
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
                        Task::batch(tasks)
                    }
                    Mode::Project(_) => self.save_before(then),
                }
            }
            (Prompt::Unsaved { then, .. }, Answer::Discard) => self.start(then),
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
                if let Some(document) = self.documents.at_mut(&path) {
                    document.reload(&mut self.analyzer);
                }
                Task::none()
            }
            // Cancel is the choice that loses nothing.
            (Prompt::ChangedOnDisk { path, .. }, Answer::KeepMine | Answer::Cancel) => {
                if let Some(document) = self.documents.at_mut(&path) {
                    document.keep();
                }
                Task::none()
            }
            (
                Prompt::ChangedOnDisk { .. },
                Answer::Save | Answer::Discard | Answer::Overwrite | Answer::Delete,
            ) => Task::none(),
            // What the editor holds now, typed after the question too.
            (Prompt::Conflict { path, .. }, Answer::Overwrite) => {
                match (&mut self.mode, self.documents.at_mut(&path)) {
                    (Mode::Folder(state), Some(document)) => {
                        // The user has seen what storage holds, so it isn't asked about again.
                        document.keep();
                        state
                            .overwrite(path, document.content())
                            .map(Message::Folder)
                    }
                    (Mode::Folder(_) | Mode::Project(_), _) => Task::none(),
                }
            }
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

        // The documents are checked against what changed on disk while the user answered.
        let Mode::Folder(state) = &mut self.mode else {
            return task;
        };
        let action = state.release(&mut self.documents, &mut self.analyzer);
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

    /// Restarts the analyzer on `workspace`, returning its events. The documents close,
    /// since they belong to what the old server analyzed.
    fn restart(&mut self, workspace: analyzer::Workspace) -> Task<Message> {
        self.close_panel();
        self.documents.clear(&mut self.analyzer);
        let events = self.analyzer.restart(workspace);
        let generation = self.analyzer.generation();
        let (events, handle) = Task::run(events, Message::Analyzer.with(generation)).abortable();
        self.analyzer_events = handle.abort_on_drop();
        events
    }

    /// Closes the palette and the panel for a new uniform, which are about what was open.
    fn close_panel(&mut self) {
        self.modal
            .take_if(|modal| matches!(modal, Modal::Palette(_) | Modal::Candidate(_)));
    }

    /// Makes the editor follow the settings and saves them.
    fn settings_changed(&mut self, now: Instant) -> Task<Message> {
        self.documents.set_dark(self.is_dark());
        Task::batch([
            self.documents
                .apply(&self.settings, now)
                .map(Message::Documents),
            self.settings_writer
                .save(&self.settings)
                .map(Message::SettingsSaved),
        ])
    }

    /// Shows the program of the main shader, or of the tab to preview in its place, and gives the
    /// analyzer its uniforms package.
    pub(super) fn program_changed(&mut self) {
        let time = self.uniforms.time();
        let uniforms = self.uniforms.uniforms();
        let previewed = self
            .previewed
            .as_ref()
            .and_then(|(id, _)| self.documents.get(*id));
        match &mut self.mode {
            Mode::Project(state) => {
                let text = self.documents.shader();
                state.text_edited(&text);
                let text = previewed.map_or(text, document::State::content);
                let program = core::Program::project(text, uniforms.clone(), time);
                self.viewer.load(&program);
            }
            // Until the first scan the folder's files are unknown, and compiling would report
            // the main file missing.
            Mode::Folder(state) if !state.is_scanned() => {
                self.viewer.wait("Loading the folder…".to_owned());
            }
            Mode::Folder(state) => {
                let file = previewed
                    .and_then(document::State::path)
                    .or_else(|| state.main());
                match file {
                    Some(file) if !core::folder::is_shader(file) => {
                        self.viewer.fail(format!("{file} is not a shader."));
                    }
                    Some(file) => match state.program(file, uniforms.clone(), time) {
                        Ok(program) => {
                            let read = self.viewer.load(&program);
                            state.compiled(read);
                        }
                        Err(error) => self.viewer.fail(error.to_string()),
                    },
                    None => self
                        .viewer
                        .wait("This folder has no main file. Set one in the explorer.".to_owned()),
                }
            }
        }
        let package = core::program::uniforms_package(time, uniforms);
        self.analyzer.set_uniforms(&package);
        self.documents
            .regenerated(&core::folder::generated(&package), &mut self.analyzer);
    }

    /// Makes `project`, saved in `file` when it is, what the editor works on.
    pub(super) fn load(&mut self, file: Option<file::Name>, project: core::Project) {
        self.close_panel();
        self.documents
            .open_project(&project.shader, &mut self.analyzer, &self.settings);
        self.uniforms = uniforms::State::new(project.uniforms, project.clock);
        self.mode = Mode::Project(project::State::new(file, project.shader));
        self.restoring = None;
        self.program_changed();
    }
}
