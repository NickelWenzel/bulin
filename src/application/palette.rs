//! What the panel that finds files and actions offers, and doing what the user picks there.

use iced::Task;
use iced::time::Instant;

use super::{Application, Message, Modal, Mode};
use crate::control::icon;
use crate::core::folder::{Kind, Path, is_skipped};
use crate::core::settings::Command;
use crate::palette::{self, Entry, Pick, Search};
use crate::{core, document, folder, layout, menu, settings};

impl Application {
    /// Opens the panel to look for `search`, or has the open one do so.
    pub(super) fn open_palette(&mut self, search: Search) -> Task<Message> {
        if let Some(Modal::Palette(state)) = &mut self.modal {
            return state.search(search).map(Message::Palette);
        }
        // Until storage lists every file, those the program can read are known.
        let known = match &self.mode {
            Mode::Folder(state) => state.texts().cloned().collect(),
            Mode::Project(_) => Vec::new(),
        };
        let (state, task) = palette::State::new(search, self.actions(), self.files(known));
        self.modal = Some(Modal::Palette(state));

        let list = match &self.mode {
            Mode::Folder(state) => {
                let session = self.sessions;
                Task::perform(folder::files(state.handle().clone()), move |files| {
                    Message::FilesListed(session, files)
                })
            }
            Mode::Project(_) => Task::none(),
        };
        Task::batch([task.map(Message::Palette), list])
    }

    /// Every action the user can take now: those picked here before, the last one first, and then
    /// the others by name.
    pub(super) fn actions(&self) -> Vec<Entry> {
        let shortcut = |command| {
            let chords = self.settings.keybindings.chords(command);
            chords
                .first()
                .map(core::settings::Chord::label)
                .unwrap_or_default()
        };
        let entry = |label: &str, shortcut, pick| Entry {
            glyph: None,
            label: label.to_owned(),
            detail: String::new(),
            shortcut,
            pick,
        };

        let mut actions = Vec::new();
        for offered in menu::Title::BAR
            .into_iter()
            .chain([menu::Title::Recent])
            .flat_map(|title| self.entries(title))
        {
            let name = offered.name().trim_end_matches('…');
            match (offered.command, &offered.message) {
                // The menu of recent places is an action of its own.
                (_, None | Some(menu::Message::OpenRecent(_)))
                | (Some(Command::ShowActions), _) => {}
                (Some(command), Some(message)) => {
                    let pick = if command.is_editor() {
                        Pick::Menu(message.clone())
                    } else {
                        Pick::Command(command)
                    };
                    actions.push(entry(command.label(), shortcut(command), pick));
                }
                (None, Some(message)) => {
                    let shortcut = offered.shortcut.clone();
                    actions.push(entry(name, shortcut, Pick::Menu(message.clone())));
                }
            }
        }

        let is_folder = matches!(self.mode, Mode::Folder(_));
        let has_document_in_front = self
            .documents
            .active()
            .is_some_and(|(id, _)| self.layout.is_shown(layout::Tab::Document(id)));
        // The menus don't offer these.
        for command in Command::ALL {
            let is_available = match command {
                Command::FocusMenuBar | Command::AddUniform => true,
                Command::FocusExplorer => is_folder,
                Command::AddComment | Command::RemoveComment => has_document_in_front,
                Command::FindNext | Command::FindPrevious => {
                    has_document_in_front && self.settings.editor.find
                }
                Command::Undo | Command::Redo => false,
                command => match command.pane() {
                    Some(number) => self.layout.has_pane(number),
                    None => command.is_editor() && has_document_in_front,
                },
            };
            if is_available {
                let pick = Pick::Command(command);
                actions.push(entry(command.label(), shortcut(command), pick));
            }
        }
        if is_folder {
            for (label, kind) in [("New File", Kind::File), ("New Folder", Kind::Dir)] {
                actions.push(entry(label, String::new(), Pick::Create(kind)));
            }
        }
        if let Some(clock) = self.uniforms.clock() {
            let toggle = if clock.is_running() {
                "Pause Time"
            } else {
                "Start Time"
            };
            actions.push(entry(toggle, String::new(), Pick::ToggleTime));
            actions.push(entry("Reset Time", String::new(), Pick::ResetTime));
        } else {
            actions.push(entry("Add Time", String::new(), Pick::AddTime));
        }

        let used = self.recent.actions();
        actions.sort_by_cached_key(|action| {
            let place = used.iter().position(|used| *used == action.label);
            (place.unwrap_or(used.len()), action.label.clone())
        });
        actions
    }

    /// The open documents, the one used last before the current one first, and then the folder's
    /// `files`, bulin's own last.
    pub(super) fn files(&self, mut files: Vec<Path>) -> Vec<Entry> {
        let mut open: Vec<_> = self.documents.tabs().iter().rev().copied().collect();
        // Picking the first one goes back to where the user was before.
        if open.len() > 1 {
            open[..].rotate_left(1);
        }
        let open: Vec<_> = open
            .into_iter()
            .filter_map(|id| Some((id, self.documents.get(id)?)))
            .collect();
        files.retain(|file| !open.iter().any(|(_, document)| document.is_at(file)));
        files.sort_by_cached_key(|file| (is_skipped(file), file.clone()));

        let place = |path: &Path| path.parent().map_or(String::new(), |dir| dir.to_string());
        let open = open.iter().map(|(id, document)| {
            let name = document::State::name(document);
            Entry {
                glyph: Some(icon::file(name)),
                label: name.to_owned(),
                detail: match document.path() {
                    Some(path) => place(path),
                    None => document.directory().unwrap_or_default().to_owned(),
                },
                shortcut: "open".to_owned(),
                pick: Pick::Document(*id),
            }
        });
        let files = files.into_iter().map(|path| Entry {
            glyph: Some(icon::file(path.name())),
            label: path.name().to_owned(),
            detail: place(&path),
            shortcut: String::new(),
            pick: Pick::File(path),
        });
        open.chain(files).collect()
    }

    /// Does what the user picked. The panel is gone by now.
    pub(super) fn pick(&mut self, pick: Pick, now: Instant) -> Task<Message> {
        // Whatever has no use for the keys leaves them to the editor.
        let focus = self.focus_document();
        let task = match pick {
            Pick::Command(command) => match settings::keymap::action(command) {
                Some(action) => {
                    let action = self
                        .documents
                        .with_active(|document| document.run(action, now, &mut self.analyzer));
                    self.document_updated(action)
                }
                None => self.run_command(command, true, now),
            },
            Pick::Menu(message) => self.handle(Message::Menu(message), now),
            Pick::Create(kind) => match &mut self.mode {
                Mode::Folder(state) => {
                    let create = state.create(kind).map(Message::Folder);
                    let shown = self.layout.collapse_sidebar(false);
                    Task::batch([self.arranged(shown), create])
                }
                Mode::Project(_) => Task::none(),
            },
            Pick::ToggleTime => {
                let action = self.uniforms.toggle_time();
                self.uniforms_updated(action, now)
            }
            Pick::ResetTime => {
                let action = self.uniforms.reset_time();
                self.uniforms_updated(action, now)
            }
            Pick::AddTime => {
                let action = self.uniforms.add_time();
                self.uniforms_updated(action, now)
            }
            Pick::Document(id) => {
                self.documents.reveal(id);
                self.focus_document()
            }
            Pick::File(path) => match &mut self.mode {
                Mode::Folder(state) => state
                    .show_file(
                        path,
                        &mut self.documents,
                        &mut self.analyzer,
                        &self.settings,
                    )
                    .map(Message::Folder),
                Mode::Project(_) => Task::none(),
            },
        };
        // What it opens may take the keys from the editor again.
        focus.chain(task)
    }
}
