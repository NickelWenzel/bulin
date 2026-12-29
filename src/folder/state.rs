//! An open folder's cell: it keeps the open documents and the preview in step with the folder's files.

#[cfg(test)]
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use iced::futures::StreamExt;
use iced::time::{self, Instant};
use iced::{Element, Subscription, Task};

use super::queue::{Op, Queue, Write, within};
use super::{Error, Handle, Watched, create_dir, read, remove, rename, scan_dir, stream, write};
use crate::action::Action;
use crate::analyzer::{Analyzer, Span};

use crate::core::folder::{
    Change, DEPENDENCY_LINES, Effect, Entry, Expect, Kind, MANIFEST, Mirror, Path, SETTINGS,
    Settings, declares_dependencies, generated, is_shader, is_skipped, package_root, root_manifest,
    same_text,
};
use crate::core::program::{self, Module, Program};
use crate::core::{self, Clock, Uniforms};
use crate::documents;
use crate::prompt::Prompt;
use crate::{document, explorer};

/// An open folder: its storage, the texts the preview compiles, its settings and its writes.
pub struct State {
    handle: Handle,
    /// Numbers this opening of the folder, so results meant for an earlier one are dropped.
    session: u64,
    mirror: Mirror,
    /// Whether the first scan arrived. Changes before it are dropped, since the scan replaces
    /// the mirror anyway.
    scanned: bool,
    queue: Queue,
    settings: Settings,
    /// Whether `settings.json` couldn't be read, so writing it would lose what it holds.
    settings_locked: bool,
    /// When the user last edited a value the settings hold, until the settings are written.
    settings_dirty_since: Option<Instant>,
    /// Whether storage refused one of bulin's own files, after which bulin writes only what the
    /// user saves.
    read_only: bool,
    /// Whether the folder no longer exists, after which bulin writes nothing.
    gone: bool,
    /// The text of the root `wesl.toml`.
    manifest: Option<String>,
    /// The package root `manifest` declares, `None` for the folder itself.
    root: Option<Path>,
    /// The modules the last compile read, `None` when it failed before telling.
    read: Option<BTreeSet<Module>>,
    explorer: explorer::State,
    /// The file being read to be opened, with what to select in it, until a later open supersedes
    /// it.
    opening: Option<(Path, Arrival)>,
    /// Whether the file being read opens to stay.
    is_kept: bool,
    /// The file the user clicked last in the explorer and when, which tells a double click.
    clicked: Option<(Path, Instant)>,
    /// Whether the user is answering a question, during which changes on disk leave the documents
    /// alone until [`State::release`] checks them again.
    held: bool,
}

#[derive(Debug, Clone)]
pub enum Message {
    Watched(u64, Watched),
    Wrote {
        session: u64,
        path: Path,
        text: String,
        expect: Expect,
        result: Result<Vec<Change>, Error>,
    },
    DirCreated {
        session: u64,
        path: Path,
        result: Result<(), Error>,
    },
    Renamed {
        session: u64,
        from: Path,
        to: Path,
        result: Result<Vec<Change>, Error>,
    },
    Removed {
        session: u64,
        path: Path,
        result: Result<Vec<Change>, Error>,
    },
    Read {
        session: u64,
        path: Path,
        result: Result<String, Error>,
    },
    Explorer(explorer::Message),
    /// The listing of the directory `dir`, `None` being the folder itself.
    Listed {
        session: u64,
        dir: Option<Path>,
        result: Result<Vec<Entry>, Error>,
    },
    /// The text of the file `path`, read to open it.
    Opened {
        session: u64,
        path: Path,
        result: Result<String, Error>,
    },
    /// Time to check whether the settings were last edited long enough ago to write them.
    SettingsDue,
}

/// What happens in a file once it is open.
enum Arrival {
    /// Nothing, so the keys stay where they are.
    Stay,
    /// Its editor takes the keys.
    Focus,
    /// Its editor selects this and takes the keys.
    Select(Span),
}

pub enum Instruction {
    /// Files the program may read changed: build and show it again.
    ProgramChanged,
    /// An op of the queue failed, and why, for the user. What waits for the queue mustn't run.
    Failed(String),
    /// Ask the user before going on. The folder leaves the documents alone until it is released.
    Ask(Prompt),
}

impl State {
    /// Opens the folder at `handle` as the `session`th opening, with the `settings` read from
    /// it. `settings_locked` says they couldn't be read, so they are never written. Writes the
    /// files bulin generates and a root `wesl.toml` when there is none.
    pub fn new(
        handle: Handle,
        session: u64,
        settings: Settings,
        settings_locked: bool,
    ) -> (Self, Task<Message>) {
        let mut state = Self {
            handle,
            session,
            mirror: Mirror::default(),
            scanned: false,
            queue: Queue::default(),
            settings,
            settings_locked,
            settings_dirty_since: None,
            read_only: false,
            gone: false,
            manifest: None,
            root: None,
            read: None,
            explorer: explorer::State::new(),
            opening: None,
            is_kept: false,
            clicked: None,
            held: false,
        };
        let generate = state.generate();
        let settings = state.persist();
        // A conflict means the folder has its own manifest, which stays as it is.
        let manifest = state.enqueue(manifest(), root_manifest(), Expect::Missing);
        let listing = state.list(None);

        (state, Task::batch([generate, settings, manifest, listing]))
    }

    /// Applies `message`, which arrived at `now`. The explorer opens files in `documents`, and
    /// changes on disk reach them by the rules for unsaved changes, asking the user when they would lose
    /// some. `notice` receives advice and the failures no queued op caused.
    pub fn update(
        &mut self,
        message: Message,
        now: Instant,
        documents: &mut documents::State,
        analyzer: &mut Analyzer,
        settings: &core::Settings,
        notice: &mut Option<String>,
    ) -> Action<Instruction, Message> {
        match message {
            Message::Watched(session, _)
            | Message::Wrote { session, .. }
            | Message::DirCreated { session, .. }
            | Message::Renamed { session, .. }
            | Message::Removed { session, .. }
            | Message::Read { session, .. }
            | Message::Listed { session, .. }
            | Message::Opened { session, .. }
                if session != self.session =>
            {
                Action::none()
            }
            Message::Watched(_, Watched::Scan(scan)) => {
                let changes = self.mirror.replace(&scan);
                changes
                    .iter()
                    .for_each(|change| self.explorer.changed(change));
                let (relevant, task, prompt) = self.apply(&changes, documents, analyzer, notice);
                let first = !self.scanned;
                self.scanned = true;

                if first
                    && let Some(main) = self.settings.main.clone()
                    && let Some(text) = self.mirror.files().get(&main).cloned()
                {
                    let main = document::Location::Folder(main);
                    let _ = documents.open(main, &text, analyzer, settings);
                }

                Action {
                    instruction: prompt
                        .map(Instruction::Ask)
                        .or_else(|| (first || relevant).then_some(Instruction::ProgramChanged)),
                    task,
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            Message::Watched(_, Watched::Changes(changes)) => {
                // The explorer lists directories itself, so it follows changes the mirror drops.
                changes
                    .iter()
                    .for_each(|change| self.explorer.changed(change));
                if !self.scanned {
                    return Action::none();
                }
                let (relevant, task, prompt) = self.apply(&changes, documents, analyzer, notice);
                Action {
                    instruction: prompt
                        .map(Instruction::Ask)
                        .or_else(|| relevant.then_some(Instruction::ProgramChanged)),
                    task,
                }
            }
            Message::Watched(_, Watched::Gone) => {
                self.gone = true;
                Action::none()
            }
            #[cfg(not(target_arch = "wasm32"))]
            Message::Watched(_, Watched::Limited) => {
                *notice = Some(
                    "bulin can't watch every directory of this folder, so it misses some changes. \
                     Raising fs.inotify.max_user_watches lets it watch more."
                        .to_owned(),
                );
                Action::none()
            }
            Message::Wrote {
                path,
                text,
                expect,
                result,
                ..
            } => {
                let next = self.queue.complete(result.is_ok());
                let mut task = next.map_or_else(Task::none, |next| self.start(next));
                // The write bulin makes on opening the folder. The user's save can look the same,
                // but then the document has unsaved changes.
                let creates_manifest = path == manifest()
                    && expect == Expect::Missing
                    && text == root_manifest()
                    && !documents
                        .at(&path)
                        .is_some_and(|(_, document)| document.is_dirty());

                let instruction = match result {
                    Ok(changes) => {
                        // The mirror leaves out bulin's own files, which the analyzer still reads.
                        if is_skipped(&path) {
                            analyzer.changed(&[(
                                path.clone(),
                                Effect::Changed,
                                Some(text.clone()),
                            )]);
                        }
                        if let Some(document) = documents.at_mut(&path) {
                            document.saved(&text);
                        }
                        changes
                            .iter()
                            .for_each(|change| self.explorer.changed(change));
                        if self.scanned {
                            let (relevant, follow_up, prompt) =
                                self.apply(&changes, documents, analyzer, notice);
                            task = Task::batch([task, follow_up]);
                            settled(prompt, relevant)
                        } else {
                            None
                        }
                    }
                    // The folder has a manifest of its own.
                    Err(Error::Conflict { .. }) if creates_manifest => None,
                    Err(Error::Conflict { disk }) => {
                        if let Some(document) = documents.at_mut(&path) {
                            let deleted = disk.is_none();
                            document.reported(disk.as_deref());
                            // While the user answers another question, the document stays dirty
                            // and is checked against storage once they have.
                            self.ask(Prompt::Conflict { path, deleted })
                                .map(Instruction::Ask)
                        } else if disk.is_some() && expect == Expect::Missing {
                            // Only a new file expects none, so this one was made in the meantime.
                            Some(Instruction::Failed(format!("{path} already exists.")))
                        } else {
                            let what = if disk.is_none() {
                                "was deleted"
                            } else {
                                "changed"
                            };
                            Some(Instruction::Failed(format!(
                                "{path} {what} on disk, so it wasn't saved."
                            )))
                        }
                    }
                    Err(error) => {
                        let is_own = creates_manifest
                            || path.as_str() == SETTINGS
                            || generated("").iter().any(|(own, _)| *own == path);
                        match error {
                            // Said once: the folder can still be left without these files.
                            Error::Denied(_) if is_own && self.read_only => None,
                            Error::Denied(reason) if is_own => {
                                self.read_only = true;
                                Some(Instruction::Failed(format!(
                                    "bulin may not write to this folder ({reason}), so it stops \
                                     writing its own files there."
                                )))
                            }
                            error => Some(Instruction::Failed(format!(
                                "Could not save {path}: {error}"
                            ))),
                        }
                    }
                };

                Action { instruction, task }
            }
            Message::Read { path, result, .. } => {
                let Some(document) = documents.at_mut(&path) else {
                    return Action::none();
                };
                let prompt = match result {
                    Ok(text) => self.follow(&path, Some(&text), document, analyzer),
                    Err(Error::Missing) => self.follow(&path, None, document, analyzer),
                    Err(error) => {
                        *notice = Some(format!("Could not read {path}: {error}"));
                        None
                    }
                };
                Action {
                    instruction: prompt.map(Instruction::Ask),
                    task: Task::none(),
                }
            }
            Message::Explorer(message) => {
                let action = self.explorer.update(message);
                let task = action.task.map(Message::Explorer);
                let reaction = match action.instruction {
                    Some(explorer::Instruction::Expand(dir)) => Action::task(self.list(Some(dir))),
                    Some(explorer::Instruction::Open(path)) => {
                        let is_double = self.clicked.replace((path.clone(), now)).is_some_and(
                            |(clicked, before)| {
                                clicked == path
                                    && now.saturating_duration_since(before) < DOUBLE_CLICK
                            },
                        );
                        self.is_kept = is_double;
                        Action::task(self.open(path, Arrival::Stay, documents, analyzer, settings))
                    }
                    Some(explorer::Instruction::Keep(path)) => {
                        self.is_kept = true;
                        Action::task(self.open(path, Arrival::Stay, documents, analyzer, settings))
                    }
                    Some(explorer::Instruction::SetMain(path)) => self.set_main(path, notice),
                    Some(
                        explorer::Instruction::Create { path, .. }
                        | explorer::Instruction::Rename { from: path, .. }
                        | explorer::Instruction::Delete(path),
                    ) if self.gone => {
                        *notice = Some(format!("{path} stays as it is: the folder is gone."));
                        Action::none()
                    }
                    Some(explorer::Instruction::Create { path, kind }) => {
                        let handle = self.handle.clone();
                        let op = match kind {
                            Kind::File => Op::Write(Write {
                                handle,
                                path,
                                text: String::new(),
                                expect: Expect::Missing,
                            }),
                            Kind::Dir => Op::CreateDir { handle, path },
                        };
                        Action::task(self.push(op))
                    }
                    Some(explorer::Instruction::Rename { from, to }) => {
                        let handle = self.handle.clone();
                        Action::task(self.push(Op::Rename { handle, from, to }))
                    }
                    Some(explorer::Instruction::Delete(path)) => Action {
                        instruction: self.ask(Prompt::Delete { path }).map(Instruction::Ask),
                        task: Task::none(),
                    },
                    None => Action::none(),
                };
                Action {
                    instruction: reaction.instruction,
                    task: Task::batch([task, reaction.task]),
                }
            }
            Message::DirCreated { path, result, .. } => {
                let next = self.queue.complete(result.is_ok());
                let task = next.map_or_else(Task::none, |next| self.start(next));
                let instruction = match result {
                    Ok(()) => {
                        self.explorer.created(path, Kind::Dir);
                        None
                    }
                    Err(error) => Some(Instruction::Failed(format!(
                        "Could not create {path}: {error}"
                    ))),
                };
                Action { instruction, task }
            }
            Message::Renamed {
                from, to, result, ..
            } => {
                let next = self.queue.complete(result.is_ok());
                let mut tasks = vec![next.map_or_else(Task::none, |next| self.start(next))];
                let instruction = match result {
                    Ok(changes) => {
                        let mut relevant = false;
                        let mut prompt = None;
                        // The documents move first, so the paths they leave don't read as their
                        // files deleted under them.
                        for document in documents.iter_mut() {
                            document.moved(&from, &to, analyzer);
                        }
                        changes
                            .iter()
                            .for_each(|change| self.explorer.changed(change));
                        // A directory without files reports none, so its listing tells of it.
                        tasks.push(self.list(to.parent()));
                        if self.scanned {
                            let applied = self.apply(&changes, documents, analyzer, notice);
                            relevant = applied.0;
                            tasks.push(applied.1);
                            prompt = applied.2;
                        }
                        if let Some(main) = self
                            .settings
                            .main
                            .as_ref()
                            .and_then(|main| moved(main, &from, &to))
                        {
                            self.settings.main = Some(main);
                            tasks.push(self.persist());
                            relevant = true;
                        }
                        settled(prompt, relevant)
                    }
                    Err(error) => Some(Instruction::Failed(format!(
                        "Could not rename {from}: {error}"
                    ))),
                };

                Action {
                    instruction,
                    task: Task::batch(tasks),
                }
            }
            Message::Removed { path, result, .. } => {
                let next = self.queue.complete(result.is_ok());
                let mut tasks = vec![next.map_or_else(Task::none, |next| self.start(next))];
                let instruction = match result {
                    Ok(changes) => {
                        let mut relevant = false;
                        let mut prompt = None;
                        // The user confirmed the delete, so the documents go with their files,
                        // unsaved changes included.
                        documents.close_within(&path, analyzer);
                        changes
                            .iter()
                            .for_each(|change| self.explorer.changed(change));
                        if self.scanned {
                            let applied = self.apply(&changes, documents, analyzer, notice);
                            relevant = applied.0;
                            tasks.push(applied.1);
                            prompt = applied.2;
                        }
                        if self
                            .settings
                            .main
                            .as_ref()
                            .is_some_and(|main| within(main, &path))
                        {
                            self.settings.main = None;
                            tasks.push(self.persist());
                            relevant = true;
                        }
                        settled(prompt, relevant)
                    }
                    Err(error) => Some(Instruction::Failed(format!(
                        "Could not delete {path}: {error}"
                    ))),
                };

                Action {
                    instruction,
                    task: Task::batch(tasks),
                }
            }
            Message::Listed { dir, result, .. } => {
                let entries = result.unwrap_or_else(|error| {
                    let name = dir
                        .as_ref()
                        .map_or_else(|| "the folder".to_owned(), Path::to_string);
                    *notice = Some(format!("Could not list {name}: {error}"));
                    Vec::new()
                });
                self.explorer.listed(dir, entries);
                Action::none()
            }
            Message::SettingsDue => match self.settings_dirty_since {
                Some(since) if now.saturating_duration_since(since) >= SETTLE => {
                    self.settings_dirty_since = None;
                    Action::task(self.persist())
                }
                Some(_) | None => Action::none(),
            },
            Message::Opened { path, result, .. } => {
                let Some((_, arrival)) = self.opening.take_if(|(opening, _)| *opening == path)
                else {
                    return Action::none();
                };
                match result {
                    Ok(text) => Action::task(
                        self.show(path, &text, &arrival, documents, analyzer, settings),
                    ),
                    Err(error) => {
                        *notice = Some(format!("Could not open {path}: {error}"));
                        Action::none()
                    }
                }
            }
        }
    }

    /// The explorer, marking the file the user works on and the main file.
    pub fn view<'a>(&'a self, documents: &'a documents::State) -> Element<'a, Message> {
        let open = match documents.active().map(|(_, document)| document.location()) {
            Some(document::Location::Folder(path)) => Some(path),
            Some(
                document::Location::Untitled
                | document::Location::File(_)
                | document::Location::Generated(_),
            )
            | None => None,
        };
        self.explorer
            .view(self.name(), open, self.settings.main.as_ref())
            .map(Message::Explorer)
    }

    /// Watches the folder for changes, starting with a scan of its files, and checks for
    /// settings to write while edits are unwritten.
    pub fn subscription(&self) -> Subscription<Message> {
        let watch = watch(self.session, &self.handle)
            .map(|(session, watched)| Message::Watched(session, watched));
        // The tick's own instant isn't `now`'s type on the web, so `update` reads `now` instead.
        let due = if self.settings_dirty_since.is_some() {
            time::every(Duration::from_millis(250)).map(|_| Message::SettingsDue)
        } else {
            Subscription::none()
        };
        Subscription::batch([watch, due])
    }

    /// The keys the explorer takes, for while nothing covers it.
    pub fn keys(&self) -> Subscription<Message> {
        self.explorer.subscription().map(Message::Explorer)
    }

    /// Gives the explorer the keys, on the file the user works on when it shows.
    pub fn focus_explorer(&mut self, documents: &documents::State) -> Task<Message> {
        let open = documents.active().and_then(|(_, document)| document.path());
        self.explorer.focus(open).map(Message::Explorer)
    }

    /// Whether the keys go to the explorer.
    pub fn is_explorer_focused(&self) -> bool {
        self.explorer.is_focused()
    }

    /// Starts naming a new file or directory in the explorer.
    pub fn create(&mut self, kind: Kind) -> Task<Message> {
        let (dir, task) = self.explorer.start(kind);
        let list = dir.map_or_else(Task::none, |dir| self.list(Some(dir)));
        Task::batch([task.map(Message::Explorer), list])
    }

    /// The files whose texts are known.
    pub fn texts(&self) -> impl Iterator<Item = &Path> {
        self.mirror.files().keys()
    }

    /// Whether the user works in the explorer, naming an entry included.
    pub fn is_in_explorer(&self) -> bool {
        self.explorer.is_focused() || self.explorer.is_editing()
    }

    /// Takes in that the explorer doesn't show any more.
    pub fn hide_explorer(&mut self) {
        self.explorer.hide();
    }

    /// Takes in that the keys go to something else than the explorer.
    pub fn blur_explorer(&mut self) {
        self.explorer.blur();
    }

    /// Queues the user's save of `path` with `text`, which was `base` when last loaded or saved.
    /// Refused once the folder is gone, with why, for the user.
    pub fn save(
        &mut self,
        path: Path,
        text: String,
        base: Option<String>,
    ) -> Result<Task<Message>, String> {
        if self.gone {
            return Err(format!("{path} can't be saved: the folder is gone."));
        }
        Ok(self
            .queue
            .save(self.handle.clone(), path, text, base)
            .map_or_else(Task::none, |next| self.start(next)))
    }

    /// Deletes the folder file or directory `path`, which the user confirmed, unless the folder is
    /// gone.
    pub fn delete(&mut self, path: Path) -> Task<Message> {
        if self.gone {
            return Task::none();
        }
        let handle = self.handle.clone();
        self.push(Op::Remove { handle, path })
    }

    /// Shows `span` of the folder file `path`, which opens until the next file does unless it is
    /// open already.
    pub fn show_span(
        &mut self,
        path: Path,
        span: Span,
        documents: &mut documents::State,
        analyzer: &mut Analyzer,
        settings: &core::Settings,
    ) -> Task<Message> {
        self.is_kept = false;
        self.open(path, Arrival::Select(span), documents, analyzer, settings)
    }

    /// The file the preview runs, if one is chosen.
    pub fn main(&self) -> Option<&Path> {
        self.settings.main.as_ref()
    }

    /// Makes `path` the main file, or says in `notice` why it can't be.
    pub fn set_main(
        &mut self,
        path: Path,
        notice: &mut Option<String>,
    ) -> Action<Instruction, Message> {
        if let Err(error) = Module::of(self.root.as_ref(), &path) {
            *notice = Some(format!("{path} can't be the main file: {error}"));
            return Action::none();
        }
        self.settings.main = Some(path);
        // Choosing a main file is a deliberate change, so it may replace settings that couldn't be
        // read.
        self.settings_locked = false;
        Action::task(self.persist()).with_instruction(Instruction::ProgramChanged)
    }

    /// Opens the main file to stay, or turns to it when it is open.
    pub fn show_main(
        &mut self,
        documents: &mut documents::State,
        analyzer: &mut Analyzer,
        settings: &core::Settings,
    ) -> Task<Message> {
        let Some(main) = self.settings.main.clone() else {
            return Task::none();
        };
        self.is_kept = true;
        self.open(main, Arrival::Stay, documents, analyzer, settings)
    }

    /// Opens the folder file `path` to stay and gives its editor the keys.
    pub fn show_file(
        &mut self,
        path: Path,
        documents: &mut documents::State,
        analyzer: &mut Analyzer,
        settings: &core::Settings,
    ) -> Task<Message> {
        self.is_kept = true;
        self.open(path, Arrival::Focus, documents, analyzer, settings)
    }

    /// Opens the folder file `path`, or turns to it when it is open, reading it first unless its text
    /// is known. `arrival` says what happens there.
    fn open(
        &mut self,
        path: Path,
        arrival: Arrival,
        documents: &mut documents::State,
        analyzer: &mut Analyzer,
        settings: &core::Settings,
    ) -> Task<Message> {
        self.opening = None;
        if let Some((id, _)) = documents.at(&path) {
            documents.reveal(id);
            if self.is_kept {
                documents.keep(id);
            }
            return arrive(&path, &arrival, documents, analyzer);
        }
        // A queued write holds newer text than storage does.
        let text = self
            .queue
            .newest(&path)
            .or_else(|| self.mirror.files().get(&path).map(String::as_str))
            .map(str::to_owned);
        if let Some(text) = text {
            return self.show(path, &text, &arrival, documents, analyzer, settings);
        }

        self.opening = Some((path.clone(), arrival));
        let session = self.session;
        Task::perform(read(self.handle.clone(), path.clone()), move |result| {
            Message::Opened {
                session,
                path,
                result,
            }
        })
    }

    /// Opens the folder file `path`, holding `text` as storage does, to stay or until the next one.
    fn show(
        &self,
        path: Path,
        text: &str,
        arrival: &Arrival,
        documents: &mut documents::State,
        analyzer: &mut Analyzer,
        settings: &core::Settings,
    ) -> Task<Message> {
        let location = document::Location::Folder(path.clone());
        let _ = if self.is_kept {
            documents.open(location, text, analyzer, settings)
        } else {
            documents.open_temporarily(location, text, analyzer, settings)
        };
        arrive(&path, arrival, documents, analyzer)
    }

    /// Keeps changes on disk from touching the documents while the user answers a question.
    pub fn hold(&mut self) {
        self.held = true;
    }

    /// Lets changes on disk reach the documents again once the user answered, checking them against
    /// what storage holds now, which may raise the next question.
    pub fn release(
        &mut self,
        documents: &mut documents::State,
        analyzer: &mut Analyzer,
    ) -> Action<Instruction, Message> {
        self.held = false;
        // A question holds the documents again, so the others are checked once it is answered.
        let prompt = documents.iter_mut().find_map(|document| {
            let document::Location::Folder(path) = document.location().clone() else {
                return None;
            };
            let disk = document.disk().map(str::to_owned);
            self.follow(&path, disk.as_deref(), document, analyzer)
        });
        Action {
            instruction: prompt.map(Instruction::Ask),
            task: Task::none(),
        }
    }

    /// Writes `text` to `path` whatever storage holds there, unless the folder is gone.
    pub fn overwrite(&mut self, path: Path, text: String) -> Task<Message> {
        if self.gone {
            return Task::none();
        }
        self.enqueue(path, text, Expect::Anything)
    }

    /// The program that runs `file` with `uniforms` and `time`.
    pub fn program(
        &self,
        file: &Path,
        uniforms: Uniforms,
        time: Option<f32>,
    ) -> Result<Program, program::Error> {
        Program::folder(
            Arc::clone(self.mirror.files()),
            self.root.clone(),
            file,
            uniforms,
            time,
        )
    }

    /// Takes in the modules the last compile read, `None` when it failed before telling.
    pub fn compiled(&mut self, read: Option<BTreeSet<Module>>) {
        self.read = read;
    }

    /// Keeps the settings' uniforms and clock, and writes them and the uniforms package for their
    /// layout right away.
    pub fn layout_changed(&mut self, uniforms: &Uniforms, clock: Option<Clock>) -> Task<Message> {
        self.settings.uniforms = uniforms.clone();
        self.settings.clock = clock;
        // Adding or removing a uniform is deliberate, so it may replace settings that couldn't be
        // read.
        self.settings_locked = false;
        self.settings_dirty_since = None;
        Task::batch([self.generate(), self.persist()])
    }

    /// Keeps the uniforms and clock the user edited at `now`, and writes the settings once a
    /// second passes without another edit, so dragging a slider doesn't write on every move.
    pub fn edited(&mut self, uniforms: &Uniforms, clock: Option<Clock>, now: Instant) {
        self.settings.uniforms = uniforms.clone();
        self.settings.clock = clock;
        // An edit is deliberate, so it may replace settings that couldn't be read.
        self.settings_locked = false;
        self.settings_dirty_since = Some(now);
    }

    /// Keeps the time on the running clock for the next settings write, without writing.
    pub fn ticked(&mut self, clock: Option<Clock>) {
        self.settings.clock = clock;
    }

    /// Keeps the uniforms and clock as the folder is left and writes the settings, so the folder
    /// reopens with them. Settings that couldn't be read stay untouched, since leaving isn't a
    /// deliberate change.
    pub fn leave(&mut self, uniforms: &Uniforms, clock: Option<Clock>) -> Task<Message> {
        self.settings.uniforms = uniforms.clone();
        self.settings.clock = clock;
        self.settings_dirty_since = None;
        self.persist()
    }

    /// Whether the first scan arrived, so the folder's files are known.
    pub fn is_scanned(&self) -> bool {
        self.scanned
    }

    /// Whether no write is queued or in flight.
    pub fn is_idle(&self) -> bool {
        self.queue.is_empty()
    }

    /// The folder's name, for a title.
    pub fn name(&self) -> &str {
        self.handle.name()
    }

    /// Where the folder is stored.
    pub fn handle(&self) -> &Handle {
        &self.handle
    }

    /// What stays wrong with the folder, for as long as it does.
    pub fn status(&self) -> Option<&str> {
        self.gone
            .then_some("The folder is gone, so bulin saves nothing. Close it to go on.")
    }

    /// The op in flight.
    #[cfg(test)]
    pub fn in_flight(&self) -> Option<&Op> {
        self.queue.ops().front()
    }

    /// The texts of the folder's files the program may read.
    #[cfg(test)]
    pub fn files(&self) -> &BTreeMap<Path, String> {
        self.mirror.files()
    }

    /// The listing the explorer shows for `dir`, `None` being the folder itself, when expanded.
    #[cfg(test)]
    pub fn listing(&self, dir: Option<&Path>) -> Option<&[Entry]> {
        self.explorer.listing(dir)
    }

    /// Applies `changes` to the mirror, the root manifest, the documents and the analyzer, returning
    /// whether the program may read a changed file, the reads and writes they call for, and what
    /// to ask the user about a document.
    fn apply(
        &mut self,
        changes: &[Change],
        documents: &mut documents::State,
        analyzer: &mut Analyzer,
        notice: &mut Option<String>,
    ) -> (bool, Task<Message>, Option<Prompt>) {
        let generated = generated("").map(|(path, _)| path);
        let mut relevant = false;
        let mut prompt = None;
        let mut regenerate = false;
        let mut tasks = Vec::new();
        let mut files = Vec::new();

        for change in changes {
            for (path, effect) in self.mirror.apply(change) {
                relevant |= self.is_relevant(&path);
                let text = match effect {
                    Effect::Created | Effect::Changed => self.mirror.files().get(&path).cloned(),
                    Effect::Removed => None,
                };
                files.push((path, effect, text));
            }
            regenerate |= matches!(change, Change::Removed(path) if generated.contains(path));

            // bulin's own changes reach the documents through their completions.
            if self.queue.is_echo(change) {
                continue;
            }
            match change {
                Change::Changed { path, .. } if documents.at(path).is_none() => {}
                Change::Changed { path, text } => match text {
                    Some(text) => {
                        if let Some(document) = documents.at_mut(path) {
                            let asked = self.follow(path, Some(text), document, analyzer);
                            prompt = prompt.or(asked);
                        }
                    }
                    // A queued write's text would be bulin's own, an echo.
                    None if self.queue.newest(path).is_some() => {}
                    None => {
                        let session = self.session;
                        let path = path.clone();
                        tasks.push(Task::perform(
                            read(self.handle.clone(), path.clone()),
                            move |result| Message::Read {
                                session,
                                path,
                                result,
                            },
                        ));
                    }
                },
                Change::Removed(path) => {
                    for document in documents.iter_mut() {
                        if let document::Location::Folder(open) = document.location().clone()
                            && within(&open, path)
                        {
                            let asked = self.follow(&open, None, document, analyzer);
                            prompt = prompt.or(asked);
                        }
                    }
                }
            }
        }
        analyzer.changed(&files);

        let manifest = self.mirror.files().get(&manifest()).cloned();
        if manifest != self.manifest {
            self.root = match manifest.as_deref().map(|text| (text, package_root(text))) {
                None => None,
                Some((text, Ok(root))) => {
                    if !declares_dependencies(text) {
                        let lines = DEPENDENCY_LINES.trim_end().replace('\n', ", ");
                        *notice = Some(format!(
                            "wesl.toml lacks bulin's packages. Add to its [dependencies]: {lines}"
                        ));
                    }
                    root
                }
                Some((_, Err(error))) => {
                    *notice = Some(format!("{error}. The folder is the package root."));
                    None
                }
            };
            self.manifest = manifest;
        }

        if regenerate {
            tasks.push(self.generate());
            tasks.push(self.persist());
        }
        (relevant, Task::batch(tasks), prompt)
    }

    /// Brings `document`, the folder file `path`, in line with storage now holding `text`, `None`
    /// when the file is gone, unless the documents are held. Returns what to ask the user when that
    /// would lose unsaved changes or the file is gone.
    fn follow(
        &mut self,
        path: &Path,
        text: Option<&str>,
        document: &mut document::State,
        analyzer: &mut Analyzer,
    ) -> Option<Prompt> {
        document.reported(text);
        if self.held {
            return None;
        }
        let Some(text) = text else {
            // A file deleted earlier was asked about then.
            document.base()?;
            document.keep();
            return self.ask(Prompt::ChangedOnDisk {
                path: path.clone(),
                deleted: true,
            });
        };

        // An echo's completion updates the document, and a base equal to `text` is up to date.
        let change = Change::Changed {
            path: path.clone(),
            text: Some(text.to_owned()),
        };
        if self.queue.is_echo(&change) || document.base().is_some_and(|base| same_text(base, text))
        {
            return None;
        }
        if same_text(text, &document.content()) {
            document.keep();
            None
        } else if !document.is_dirty() {
            document.reload(analyzer);
            None
        } else {
            self.ask(Prompt::ChangedOnDisk {
                path: path.clone(),
                deleted: false,
            })
        }
    }

    /// `prompt`, holding the documents until the user answers, unless they answer another question
    /// already.
    fn ask(&mut self, prompt: Prompt) -> Option<Prompt> {
        if self.held {
            return None;
        }
        self.held = true;
        Some(prompt)
    }

    /// Whether the program may read the file `path`, which changed.
    fn is_relevant(&self, path: &Path) -> bool {
        *path == manifest()
            || self.settings.main.as_ref() == Some(path)
            || match &self.read {
                Some(read) => {
                    Module::of(self.root.as_ref(), path).is_ok_and(|module| read.contains(&module))
                }
                None => is_shader(path),
            }
    }

    /// Writes the packages bulin generates, unless bulin doesn't write to the folder.
    fn generate(&mut self) -> Task<Message> {
        if self.read_only || self.gone {
            return Task::none();
        }
        let package = program::uniforms_package(
            self.settings.clock.map(|clock| clock.seconds()),
            &self.settings.uniforms,
        );
        let tasks = generated(&package)
            .into_iter()
            .map(|(path, text)| self.enqueue(path, text, Expect::Anything))
            .collect::<Vec<_>>();
        Task::batch(tasks)
    }

    /// Writes `settings.json`, unless it couldn't be read or bulin doesn't write to the folder.
    fn persist(&mut self) -> Task<Message> {
        if self.settings_locked || self.read_only || self.gone {
            return Task::none();
        }
        let settings = Path::new(SETTINGS).expect("invariant: the settings path is valid");
        self.enqueue(settings, self.settings.to_json(), Expect::Anything)
    }

    /// Queues a write of `text` to `path`, starting it when nothing else is in flight.
    fn enqueue(&mut self, path: Path, text: String, expect: Expect) -> Task<Message> {
        self.push(Op::Write(Write {
            handle: self.handle.clone(),
            path,
            text,
            expect,
        }))
    }

    /// Queues `op`, starting it when nothing else is in flight.
    fn push(&mut self, op: Op) -> Task<Message> {
        self.queue
            .push(op)
            .map_or_else(Task::none, |next| self.start(next))
    }

    /// Lists the directory `dir`, `None` being the folder itself, for the explorer.
    fn list(&self, dir: Option<Path>) -> Task<Message> {
        let session = self.session;
        Task::perform(scan_dir(self.handle.clone(), dir.clone()), move |result| {
            Message::Listed {
                session,
                dir,
                result,
            }
        })
    }

    /// Runs `next`, the op the queue just put in flight.
    fn start(&self, next: Op) -> Task<Message> {
        let session = self.session;
        match next {
            Op::Write(Write {
                handle,
                path,
                text,
                expect,
            }) => Task::perform(
                write(handle, path.clone(), text.clone(), expect.clone()),
                move |result| Message::Wrote {
                    session,
                    path,
                    text,
                    expect,
                    result,
                },
            ),
            Op::CreateDir { handle, path } => {
                Task::perform(create_dir(handle, path.clone()), move |result| {
                    Message::DirCreated {
                        session,
                        path,
                        result,
                    }
                })
            }
            Op::Rename { handle, from, to } => {
                Task::perform(rename(handle, from.clone(), to.clone()), move |result| {
                    Message::Renamed {
                        session,
                        from,
                        to,
                        result,
                    }
                })
            }
            Op::Remove { handle, path } => {
                Task::perform(remove(handle, path.clone()), move |result| {
                    Message::Removed {
                        session,
                        path,
                        result,
                    }
                })
            }
        }
    }
}

/// Does what `arrival` says in the open folder file `path`.
fn arrive(
    path: &Path,
    arrival: &Arrival,
    documents: &mut documents::State,
    analyzer: &mut Analyzer,
) -> Task<Message> {
    let Some(document) = documents.at_mut(path) else {
        return Task::none();
    };
    match arrival {
        Arrival::Stay => Task::none(),
        Arrival::Focus => document.focus(),
        Arrival::Select(span) => {
            document.select(span, analyzer);
            document.focus()
        }
    }
}

/// Watches the folder at `handle` for the `session`th opening: first a scan of its files, then
/// what changes, each tagged with `session`.
pub fn watch(session: u64, handle: &Handle) -> Subscription<(u64, Watched)> {
    Subscription::run_with((session, handle.clone()), |(session, handle)| {
        let session = *session;
        stream(handle.clone()).map(move |watched| (session, watched))
    })
}

/// What an op that succeeded tells the App: the question it raises, else whether the program may
/// read a changed file.
fn settled(prompt: Option<Prompt>, relevant: bool) -> Option<Instruction> {
    prompt
        .map(Instruction::Ask)
        .or_else(|| relevant.then_some(Instruction::ProgramChanged))
}

/// Where `path` is once `from` moved to `to`, when it is `from` or lies in it.
fn moved(path: &Path, from: &Path, to: &Path) -> Option<Path> {
    if path == from {
        return Some(to.clone());
    }
    let rest = path.strip_prefix(from)?;
    Some(
        Path::in_dir(Some(to), rest)
            .expect("invariant: a path's segments stay valid under another directory"),
    )
}

/// How long after a click another one on the same file makes a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// How long the settings stay unwritten after the last edit.
const SETTLE: Duration = Duration::from_secs(1);

/// The root `wesl.toml`.
fn manifest() -> Path {
    Path::new(MANIFEST).expect("invariant: the manifest path is valid")
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use iced::time::Instant;
    use matcha_iced::lsp::client::Events;

    use super::*;
    use crate::analyzer::Workspace;
    use crate::core::folder::MAX_TEXT;
    use crate::core::uniform::Type;

    fn path(text: &str) -> Path {
        Path::new(text).unwrap()
    }

    fn handle() -> Handle {
        Handle::new(PathBuf::from("/folder"))
    }

    /// The write `op` is.
    fn written(op: Option<Op>) -> Write {
        match op {
            Some(Op::Write(write)) => write,
            other => panic!("not a write: {other:?}"),
        }
    }

    fn changed(file: &str, text: Option<&str>) -> Change {
        Change::Changed {
            path: path(file),
            text: text.map(str::to_owned),
        }
    }

    /// An open folder with its main file in the document, the initial writes done.
    struct Open {
        state: State,
        documents: documents::State,
        analyzer: Analyzer,
        _events: Events,
        notice: Option<String>,
    }

    impl Open {
        fn new(files: &[(&str, &str)]) -> Self {
            let settings = Settings::new(Some(path("main.wesl")), Uniforms::default(), None);
            let (mut state, _) = State::new(handle(), 1, settings, false);
            while state.queue.complete(true).is_some() {}
            let (analyzer, events) = Analyzer::start(Workspace::Scratch);
            let mut open = Self {
                state,
                documents: documents::State::default(),
                analyzer,
                _events: events,
                notice: None,
            };

            let scan = files
                .iter()
                .map(|(file, text)| (path(file), Some((*text).to_owned())))
                .collect();
            let instruction = open.update(Message::Watched(1, Watched::Scan(scan)));
            assert!(matches!(instruction, Some(Instruction::ProgramChanged)));
            open
        }

        fn update(&mut self, message: Message) -> Option<Instruction> {
            self.update_at(message, Instant::now())
        }

        fn update_at(&mut self, message: Message, now: Instant) -> Option<Instruction> {
            self.state
                .update(
                    message,
                    now,
                    &mut self.documents,
                    &mut self.analyzer,
                    &core::Settings::default(),
                    &mut self.notice,
                )
                .instruction
        }

        fn changes(&mut self, changes: Vec<Change>) -> Option<Instruction> {
            self.update(Message::Watched(1, Watched::Changes(changes)))
        }

        fn explore(&mut self, message: explorer::Message) -> Option<Instruction> {
            self.update(Message::Explorer(message))
        }

        /// Opens `file`, which isn't in the mirror, with `result` as what reading it gave.
        fn open_read(&mut self, file: &str, result: Result<String, Error>) {
            let _ = self.explore(explorer::Message::Open(path(file)));
            let _ = self.update(Message::Opened {
                session: 1,
                path: path(file),
                result,
            });
        }

        /// Types `text` at the caret, which starts at the start of the document.
        fn type_text(&mut self, text: &str) {
            for character in text.chars() {
                let _ = self.documents.with_active(|document| {
                    document.update(
                        document::Message::Editor(matcha_iced::Event::Editor(
                            matcha_iced::Action::Type(character),
                        )),
                        Instant::now(),
                        &mut self.analyzer,
                    )
                });
            }
        }

        fn document(&self) -> &document::State {
            self.documents.active().expect("a document is open").1
        }

        /// Saves the document, returning the text the write carries.
        fn save(&mut self) -> String {
            let action = save_active(self);
            let Some(document::Save { path, text, base }) = action.instruction else {
                panic!("a folder file saves through the folder");
            };
            let _ = self.state.save(path, text.clone(), base).unwrap();
            text
        }

        fn wrote(
            &mut self,
            file: &str,
            text: &str,
            result: Result<Vec<Change>, Error>,
        ) -> Option<Instruction> {
            self.update(Message::Wrote {
                session: 1,
                path: path(file),
                text: text.to_owned(),
                expect: Expect::Anything,
                result,
            })
        }
    }

    /// Asks the active document for what it saves.
    fn save_active(open: &mut Open) -> crate::action::Action<document::Save, documents::Message> {
        let (id, _) = open.documents.active().expect("a document is open");
        open.documents.save(id)
    }

    fn main_module() -> Module {
        Module::of(None, &path("main.wesl")).unwrap()
    }

    #[test]
    fn a_stale_completion_still_advances_the_queue() {
        let mut open = Open::new(&[("main.wesl", "a")]);
        open.type_text("x");
        let text = open.save();
        open.documents.open(
            document::Location::Untitled,
            "elsewhere",
            &mut open.analyzer,
            &core::Settings::default(),
        );

        let changes = vec![changed("main.wesl", Some(&text))];
        let _ = open.update(Message::Wrote {
            session: 1,
            path: path("main.wesl"),
            text,
            expect: Expect::Anything,
            result: Ok(changes),
        });

        assert!(open.state.is_idle());
        assert_eq!(open.document().content(), "elsewhere");
    }

    #[test]
    fn an_echo_changes_nothing() {
        let mut open = Open::new(&[("main.wesl", "a")]);
        open.type_text("x");
        let text = open.save();
        assert!(open.document().is_dirty());

        let changes = vec![changed("main.wesl", Some(&text))];
        open.wrote("main.wesl", &text, Ok(changes.clone()));
        assert!(!open.document().is_dirty());

        assert!(open.changes(changes).is_none());
        assert!(!open.document().is_dirty());
        assert_eq!(open.notice, None);
    }

    #[test]
    fn an_unrelated_change_doesnt_recompile() {
        let mut open = Open::new(&[("main.wesl", "a"), ("other.wesl", "o")]);
        open.state.compiled(Some(BTreeSet::from([main_module()])));

        assert!(
            open.changes(vec![changed("other.wesl", Some("o2"))])
                .is_none()
        );
        assert!(open.changes(vec![changed("new.wesl", Some("n"))]).is_none());
    }

    #[test]
    fn a_relevant_change_recompiles() {
        let mut open = Open::new(&[("main.wesl", "a"), ("lib.wesl", "l")]);
        let lib = Module::of(None, &path("lib.wesl")).unwrap();
        open.state
            .compiled(Some(BTreeSet::from([main_module(), lib])));

        assert!(matches!(
            open.changes(vec![changed("lib.wesl", Some("l2"))]),
            Some(Instruction::ProgramChanged)
        ));
        assert!(matches!(
            open.changes(vec![Change::Removed(path("lib.wesl"))]),
            Some(Instruction::ProgramChanged)
        ));
        assert!(matches!(
            open.changes(vec![changed("wesl.toml", Some(&root_manifest()))]),
            Some(Instruction::ProgramChanged)
        ));
    }

    #[test]
    fn a_failed_compile_makes_every_shader_change_relevant() {
        let mut open = Open::new(&[("main.wesl", "a"), ("other.wesl", "o")]);
        open.state.compiled(None);

        assert!(matches!(
            open.changes(vec![changed("other.wesl", Some("o2"))]),
            Some(Instruction::ProgramChanged)
        ));
        assert!(open.changes(vec![changed("notes.md", None)]).is_none());
    }

    #[test]
    fn a_clean_document_reloads_silently() {
        let mut open = Open::new(&[("main.wesl", "a")]);

        let _ = open.changes(vec![changed("main.wesl", Some("b"))]);

        assert_eq!(open.document().content(), "b");
        assert_eq!(open.document().base(), Some("b"));
        assert!(!open.document().is_dirty());
        assert_eq!(open.notice, None);
    }

    /// Releases the document after the user answered, returning what the folder asks next.
    fn release(open: &mut Open) -> Option<Instruction> {
        open.state
            .release(&mut open.documents, &mut open.analyzer)
            .instruction
    }

    #[test]
    fn a_dirty_document_asks_and_keeps_its_text() {
        let mut open = Open::new(&[("main.wesl", "a")]);
        open.type_text("x");

        let instruction = open.changes(vec![changed("main.wesl", Some("b"))]);

        assert!(matches!(
            instruction,
            Some(Instruction::Ask(Prompt::ChangedOnDisk {
                deleted: false,
                ..
            }))
        ));
        assert_eq!(open.document().content(), "xa");
        assert_eq!(open.document().base(), Some("a"));
        assert!(open.document().is_dirty());
        assert_eq!(open.notice, None);

        open.documents.at_mut(&path("main.wesl")).unwrap().keep();
        assert_eq!(open.document().base(), Some("b"));
        assert!(release(&mut open).is_none());

        let instruction = open.changes(vec![Change::Removed(path("main.wesl"))]);
        assert!(matches!(
            instruction,
            Some(Instruction::Ask(Prompt::ChangedOnDisk {
                deleted: true,
                ..
            }))
        ));
        assert_eq!(open.document().base(), None);
        assert_eq!(open.document().content(), "xa");
    }

    #[test]
    fn deleting_a_clean_document_asks_and_keeps_it() {
        let mut open = Open::new(&[("main.wesl", "a")]);

        let instruction = open.changes(vec![Change::Removed(path("main.wesl"))]);

        assert!(matches!(
            instruction,
            Some(Instruction::Ask(Prompt::ChangedOnDisk {
                deleted: true,
                ..
            }))
        ));
        assert_eq!(open.document().content(), "a");
        assert!(open.document().is_dirty());
    }

    #[test]
    fn a_conflict_on_save_asks_and_keeps_base() {
        let mut open = Open::new(&[("main.wesl", "a")]);
        open.type_text("x");
        let text = open.save();

        let disk = Some("disk".to_owned());
        let instruction = open.update(Message::Wrote {
            session: 1,
            path: path("main.wesl"),
            text,
            expect: Expect::Text("a".to_owned()),
            result: Err(Error::Conflict { disk }),
        });

        assert!(matches!(
            instruction,
            Some(Instruction::Ask(Prompt::Conflict { deleted: false, .. }))
        ));
        assert_eq!(open.document().base(), Some("a"));
        assert!(open.document().is_dirty());
        assert_eq!(open.notice, None);
        assert!(open.state.is_idle());

        open.documents
            .at_mut(&path("main.wesl"))
            .unwrap()
            .reload(&mut open.analyzer);
        assert_eq!(
            open.document().content(),
            "disk",
            "Reload takes what storage holds"
        );
        assert!(!open.document().is_dirty());
    }

    #[test]
    fn changes_while_held_wait_for_the_release() {
        let mut open = Open::new(&[("main.wesl", "a")]);
        open.type_text("x");
        open.state.hold();

        for text in ["b", "c"] {
            let instruction = open.changes(vec![changed("main.wesl", Some(text))]);
            assert!(!matches!(instruction, Some(Instruction::Ask(_))));
        }
        assert_eq!(open.state.mirror.files()[&path("main.wesl")], "c");
        assert_eq!(open.document().base(), Some("a"));

        assert!(matches!(
            release(&mut open),
            Some(Instruction::Ask(Prompt::ChangedOnDisk {
                deleted: false,
                ..
            }))
        ));
        open.documents
            .at_mut(&path("main.wesl"))
            .unwrap()
            .reload(&mut open.analyzer);
        assert_eq!(
            open.document().content(),
            "c",
            "Reload takes the newest text"
        );
    }

    #[test]
    fn a_refused_write_stops_generated_writes_but_not_saves() {
        let mut open = Open::new(&[("main.wesl", "a")]);
        let _ = open.state.layout_changed(&Uniforms::default(), None);
        let refused = written(open.state.in_flight().cloned());
        let instruction = open.wrote(
            refused.path.as_str(),
            &refused.text,
            Err(Error::Denied("read-only".to_owned())),
        );
        assert!(matches!(
            instruction,
            Some(Instruction::Failed(reason))
                if reason.starts_with("bulin may not write to this folder (read-only)")
        ));
        assert_eq!(open.notice, None);
        while open.state.queue.complete(true).is_some() {}

        let _ = open.state.layout_changed(&Uniforms::default(), None);
        assert!(
            open.state.is_idle(),
            "generated files aren't written any more"
        );

        open.type_text("x");
        let text = open.save();
        assert_eq!(
            open.state.queue.newest(&path("main.wesl")),
            Some(text.as_str())
        );
        assert_eq!(open.notice, None);
    }

    #[test]
    fn changes_before_the_first_scan_are_discarded() {
        let settings = Settings::new(Some(path("main.wesl")), Uniforms::default(), None);
        let (mut state, _) = State::new(handle(), 1, settings, false);
        let (mut analyzer, _events) = Analyzer::start(Workspace::Scratch);
        let mut documents = documents::State::default();
        let mut notice = None;
        let mut update = |state: &mut State, message| {
            state
                .update(
                    message,
                    Instant::now(),
                    &mut documents,
                    &mut analyzer,
                    &core::Settings::default(),
                    &mut notice,
                )
                .instruction
        };

        let changes = vec![changed("main.wesl", Some("early"))];
        assert!(update(&mut state, Message::Watched(1, Watched::Changes(changes))).is_none());
        assert!(state.mirror.files().is_empty());

        let scan = BTreeMap::from([(path("main.wesl"), Some("scanned".to_owned()))]);
        assert!(update(&mut state, Message::Watched(1, Watched::Scan(scan))).is_some());
        assert_eq!(documents.active().unwrap().1.content(), "scanned");
    }

    #[test]
    fn a_stale_session_is_dropped() {
        let mut open = Open::new(&[("main.wesl", "a")]);
        let in_flight = open.state.queue.ops().len();
        open.type_text("x");
        let _ = open.save();

        let stale = vec![changed("main.wesl", Some("stale"))];
        assert!(
            open.update(Message::Watched(0, Watched::Changes(stale.clone())))
                .is_none()
        );
        assert!(
            open.update(Message::Wrote {
                session: 0,
                path: path("main.wesl"),
                text: "stale".to_owned(),
                expect: Expect::Anything,
                result: Ok(stale),
            })
            .is_none()
        );

        assert_eq!(open.state.queue.ops().len(), in_flight + 1);
        assert_eq!(open.state.mirror.files()[&path("main.wesl")], "a");
        assert_eq!(open.document().content(), "xa");
    }

    #[test]
    fn set_main_rejects_an_invalid_module_name() {
        let mut open = Open::new(&[("main.wesl", "a"), ("my-shader.wesl", "m")]);

        let instruction = open.explore(explorer::Message::SetMain(path("my-shader.wesl")));

        assert!(instruction.is_none());
        assert!(
            open.notice.as_deref().unwrap().contains("`my-shader`"),
            "{:?}",
            open.notice
        );
        assert_eq!(open.state.settings.main, Some(path("main.wesl")));
        assert!(open.state.is_idle());
    }

    #[test]
    fn set_main_writes_settings_and_recompiles() {
        let mut open = Open::new(&[("main.wesl", "a"), ("other.wesl", "o")]);

        let instruction = open.explore(explorer::Message::SetMain(path("other.wesl")));

        assert!(matches!(instruction, Some(Instruction::ProgramChanged)));
        let write = written(open.state.in_flight().cloned());
        assert_eq!(write.path, path(SETTINGS));
        assert_eq!(
            Settings::from_json(&write.text).unwrap().main,
            Some(path("other.wesl"))
        );
    }

    #[test]
    fn opening_a_file_keeps_unsaved_changes_to_another() {
        let mut open = Open::new(&[("main.wesl", "a"), ("other.wesl", "o")]);
        open.type_text("x");

        let instruction = open.explore(explorer::Message::Open(path("other.wesl")));
        assert!(instruction.is_none());
        assert_eq!(open.document().content(), "o");
        let (_, main) = open.documents.at(&path("main.wesl")).unwrap();
        assert_eq!(main.content(), "xa");
        assert!(main.is_dirty());
    }

    #[test]
    fn typing_while_a_file_is_read_is_kept() {
        let mut open = Open::new(&[("main.wesl", "a")]);

        let _ = open.explore(explorer::Message::Open(path("notes.md")));
        open.type_text("x");
        let instruction = open.update(Message::Opened {
            session: 1,
            path: path("notes.md"),
            result: Ok("notes".to_owned()),
        });

        assert!(instruction.is_none());
        assert_eq!(open.document().content(), "notes");
        let (_, main) = open.documents.at(&path("main.wesl")).unwrap();
        assert_eq!(main.content(), "xa");
    }

    /// The open files, the active one last, with `~` behind the temporary one.
    fn shown(open: &Open) -> Vec<String> {
        let documents = &open.documents;
        documents
            .tabs()
            .iter()
            .map(|id| {
                let mark = if documents.is_temporary(*id) { "~" } else { "" };
                format!("{}{mark}", documents.get(*id).unwrap().name())
            })
            .collect()
    }

    fn three() -> Open {
        Open::new(&[("main.wesl", "a"), ("b.wesl", "b"), ("c.wesl", "c")])
    }

    #[test]
    fn a_click_shows_a_file_until_the_next_one() {
        let mut open = three();
        assert_eq!(shown(&open), ["main.wesl"], "the main file stays");

        let _ = open.explore(explorer::Message::Open(path("b.wesl")));
        assert_eq!(shown(&open), ["main.wesl", "b.wesl~"]);
        let _ = open.explore(explorer::Message::Open(path("c.wesl")));
        assert_eq!(shown(&open), ["main.wesl", "c.wesl~"]);

        let _ = open.explore(explorer::Message::Open(path("main.wesl")));
        assert_eq!(shown(&open), ["c.wesl~", "main.wesl"], "nothing opened");
    }

    #[test]
    fn a_shown_file_stays_once_it_is_changed_or_saved() {
        let mut open = three();
        let _ = open.explore(explorer::Message::Open(path("b.wesl")));
        open.type_text("x");
        assert_eq!(shown(&open), ["main.wesl", "b.wesl"]);

        let _ = open.explore(explorer::Message::Open(path("c.wesl")));
        let _ = save_active(&mut open);
        assert_eq!(shown(&open), ["main.wesl", "b.wesl", "c.wesl"]);
    }

    #[test]
    fn a_double_click_opens_a_file_to_stay() {
        let mut open = three();
        let now = Instant::now();
        let mut click = |file: &str, after: u64| {
            let click = Message::Explorer(explorer::Message::Open(path(file)));
            let _ = open.update_at(click, now + Duration::from_millis(after));
            shown(&open)
        };

        assert_eq!(click("b.wesl", 0), ["main.wesl", "b.wesl~"]);
        assert_eq!(click("c.wesl", 100), ["main.wesl", "c.wesl~"]);
        assert_eq!(click("c.wesl", 5000), ["main.wesl", "c.wesl~"]);
        assert_eq!(click("c.wesl", 5200), ["main.wesl", "c.wesl"]);
    }

    #[test]
    fn enter_opens_the_selected_file_to_stay() {
        let mut open = Open::new(&[("main.wesl", "a")]);
        open.open_read("notes.md", Ok("notes".to_owned()));
        assert_eq!(shown(&open), ["main.wesl", "notes.md~"]);

        let entry = Entry {
            kind: Kind::File,
            path: path("notes.md"),
        };
        let _ = open.update(Message::Listed {
            session: 1,
            dir: None,
            result: Ok(vec![entry]),
        });
        let _ = open.explore(explorer::Message::Activate);
        assert_eq!(shown(&open), ["main.wesl", "notes.md"]);
    }

    #[test]
    fn opening_an_open_file_turns_to_it() {
        let mut open = Open::new(&[("main.wesl", "a"), ("other.wesl", "o")]);
        open.type_text("x");

        let _ = open.explore(explorer::Message::Open(path("other.wesl")));
        let _ = open.explore(explorer::Message::Open(path("main.wesl")));

        assert_eq!(open.document().content(), "xa");
        assert_eq!(open.documents.tabs().len(), 2);
    }

    #[test]
    fn an_opened_file_becomes_the_active_document() {
        let mut open = Open::new(&[("main.wesl", "a"), ("other.wesl", "o")]);

        let _ = open.explore(explorer::Message::Open(path("other.wesl")));
        assert_eq!(open.document().content(), "o");

        open.open_read("notes.md", Ok("notes".to_owned()));
        assert_eq!(open.document().content(), "notes");
        assert!(matches!(
            open.document().location(),
            document::Location::Folder(file) if *file == path("notes.md")
        ));

        let _ = open.explore(explorer::Message::Open(path("late.md")));
        let _ = open.explore(explorer::Message::Open(path("other.wesl")));
        let _ = open.update(Message::Opened {
            session: 1,
            path: path("late.md"),
            result: Ok("late".to_owned()),
        });
        assert_eq!(
            open.document().content(),
            "o",
            "a later open supersedes a read"
        );
        assert_eq!(open.notice, None);
    }

    #[test]
    fn a_large_or_binary_file_doesnt_open() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("big.wesl"), vec![b'a'; MAX_TEXT + 1]).unwrap();
        std::fs::write(dir.path().join("binary.wesl"), [0xff, 0xfe]).unwrap();
        let disk = Handle::new(dir.path().to_owned());
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let mut open = Open::new(&[("main.wesl", "a")]);

        for (file, why) in [("big.wesl", "1 MiB"), ("binary.wesl", "UTF-8")] {
            let result = runtime.block_on(read(disk.clone(), path(file)));
            open.open_read(file, result);

            assert_eq!(open.document().content(), "a");
            let notice = open.notice.take().unwrap();
            assert!(
                notice.starts_with(&format!("Could not open {file}")),
                "{notice}"
            );
            assert!(notice.contains(why), "{notice}");
        }
    }

    #[test]
    fn bulin_documents_are_read_only() {
        let mut open = Open::new(&[("main.wesl", "a")]);
        let [_, (bulin, source), _, (uniforms, _)] = generated("old");

        open.open_read(bulin.as_str(), Ok(source.clone()));
        open.type_text("x");
        assert_eq!(open.document().content(), source);
        assert!(!open.document().is_dirty());
        assert!(save_active(&mut open).instruction.is_none());

        open.open_read(uniforms.as_str(), Ok("old".to_owned()));
        open.wrote(
            uniforms.as_str(),
            "new",
            Ok(vec![changed(uniforms.as_str(), Some("new"))]),
        );
        assert_eq!(open.document().content(), "new", "bulin's writes reach it");
        assert!(!open.document().is_dirty());
    }

    fn radius(value: f32) -> Uniforms {
        let mut uniforms = Uniforms::default();
        uniforms.add("radius", Type::Float(value)).unwrap();
        uniforms
    }

    /// The settings the write in flight carries, when it writes them.
    fn written_settings(state: &State) -> Option<Settings> {
        let Op::Write(write) = state.in_flight()? else {
            return None;
        };
        (write.path == path(SETTINGS)).then(|| Settings::from_json(&write.text).unwrap())
    }

    #[test]
    fn settings_are_written_one_second_after_the_last_edit() {
        let mut open = Open::new(&[("main.wesl", "a")]);
        let t0 = Instant::now();
        let at = |seconds: f32| t0 + Duration::from_secs_f32(seconds);

        open.state.edited(&radius(0.5), None, t0);
        let _ = open.update_at(Message::SettingsDue, at(0.5));
        assert!(open.state.is_idle());

        open.state.edited(&radius(0.7), None, at(0.8));
        let _ = open.update_at(Message::SettingsDue, at(1.5));
        assert!(open.state.is_idle(), "the second edit restarts the wait");

        let _ = open.update_at(Message::SettingsDue, at(1.9));
        assert_eq!(written_settings(&open.state).unwrap().uniforms, radius(0.7));
        assert_eq!(open.state.queue.ops().len(), 1);
        assert_eq!(open.state.settings_dirty_since, None);
    }

    #[test]
    fn ticks_dont_persist() {
        let mut open = Open::new(&[("main.wesl", "a")]);
        let mut clock = Clock::started();

        for _ in 0..100 {
            clock.advance(Duration::from_millis(10));
            open.state.ticked(Some(clock));
        }

        assert_eq!(open.state.settings_dirty_since, None);
        assert!(open.state.is_idle());
        assert_eq!(open.state.settings.clock, Some(clock));
    }

    #[test]
    fn a_layout_change_writes_settings_right_away() {
        let mut open = Open::new(&[("main.wesl", "a")]);
        open.state.edited(&radius(0.5), None, Instant::now());

        let _ = open
            .state
            .layout_changed(&radius(0.5), Some(Clock::started()));

        let queued = open
            .state
            .queue
            .ops()
            .iter()
            .filter_map(|op| match op {
                Op::Write(write) => Some(write.path.as_str()),
                Op::CreateDir { .. } | Op::Rename { .. } | Op::Remove { .. } => None,
            })
            .collect::<Vec<_>>();
        assert!(queued.contains(&SETTINGS), "{queued:?}");
        let settings = open.state.queue.newest(&path(SETTINGS)).unwrap();
        let settings = Settings::from_json(settings).unwrap();
        assert_eq!(settings.uniforms, radius(0.5));
        assert_eq!(settings.clock, Some(Clock::started()));
        assert_eq!(open.state.settings_dirty_since, None);
    }

    #[test]
    fn leaving_writes_the_elapsed_clock() {
        let mut open = Open::new(&[("main.wesl", "a")]);
        let mut clock = Clock::started();
        for _ in 0..50 {
            clock.advance(Duration::from_millis(100));
            open.state.ticked(Some(clock));
        }
        assert!(open.state.is_idle());

        let _ = open.state.leave(&Uniforms::default(), Some(clock));

        let settings = written_settings(&open.state).unwrap();
        assert_eq!(settings.clock.unwrap().seconds(), clock.seconds());
        assert!(clock.seconds() > 4.9);
    }

    #[test]
    fn locked_settings_are_not_overwritten_on_leave() {
        let (mut state, _) = State::new(handle(), 1, Settings::default(), true);
        while state.queue.complete(true).is_some() {}

        let _ = state.leave(&radius(0.5), None);
        assert!(state.is_idle(), "leaving isn't a deliberate change");

        state.edited(&radius(0.7), None, Instant::now());
        let _ = state.leave(&radius(0.7), None);
        assert_eq!(written_settings(&state).unwrap().uniforms, radius(0.7));
    }

    #[test]
    fn a_crlf_echo_is_still_an_echo() {
        let mut open = Open::new(&[("main.wesl", "a\nb")]);
        open.type_text("x\n");
        let text = open.save();
        open.type_text("y");

        let _ = open.changes(vec![changed(
            "main.wesl",
            Some(&text.replace('\n', "\r\n")),
        )]);

        assert_eq!(open.notice, None);
        assert_eq!(open.document().content(), "x\nya\nb");
        assert_eq!(open.document().base(), Some("a\nb"));
    }
}
