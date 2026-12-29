//! The open documents: which there are, which one the user works on and which one is the project's
//! shader.

use std::collections::BTreeMap;
use std::sync::Arc;

use iced::time::Instant;
use iced::{Function, Subscription, Task};
use matcha_iced::lsp::client;
use matcha_iced::lsp::update::jump;

use crate::action::Action;
use crate::analyzer::{Analyzer, Span};
use crate::core::{self, folder::Path};
use crate::document::{self, Location};
use crate::file;
use crate::history::{self, File};
use crate::layout::arrangement::Tab;

/// Names an open document for as long as it is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Id(u64);

#[cfg(test)]
impl Id {
    pub fn numbered(number: u64) -> Self {
        Self(number)
    }
}

#[derive(Default)]
pub struct State {
    open: BTreeMap<Id, document::State>,
    /// Whether the window is dark, which the colors of the code go with.
    is_dark: bool,
    /// The documents that have a tab, the one the user works on last and the others in the order
    /// they were last used.
    recent: Vec<Id>,
    /// The document that is the project's shader, `None` in a folder. It stays open when its tab is
    /// closed, since the project needs it.
    main: Option<Id>,
    /// The document that only shows until the next one does, since the user just looks at it.
    temporary: Option<Id>,
    /// The document that wants its tab in front, since it was opened or asked for.
    revealed: Option<Id>,
    /// Where the cursor was before it jumped.
    history: history::State,
    /// Whether the cursor went to a definition since the history last heard of it.
    jumped: bool,
    /// How many documents were ever opened, which numbers the next one.
    opened: u64,
    /// Whether the user picks a file to open.
    is_picking: bool,
    /// Why the last file couldn't be opened, until the next file action.
    failure: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Message {
    Document(Id, document::Message),
    /// The file the user picked to open, with its text.
    FileOpened(Result<(file::Name, Arc<String>), file::Error>),
}

impl State {
    /// Opens the document at `location`, holding `text` as storage does, and has its tab come to the
    /// front. A file that is open already keeps its document, which takes `text` in unless it has
    /// unsaved changes.
    pub fn open(
        &mut self,
        location: Location,
        text: &str,
        analyzer: &mut Analyzer,
        settings: &core::Settings,
    ) -> Id {
        let open = match &location {
            Location::Untitled => None,
            Location::File(_) | Location::Folder(_) | Location::Generated(_) => {
                self.find(&location)
            }
        };
        if let Some(id) = open
            && let Some(document) = self.open.get_mut(&id)
        {
            if !document.is_dirty() && document.content() != text {
                document.reported(Some(text));
                document.reload(analyzer);
            }
            self.reveal(id);
            return id;
        }

        let mut document = document::State::open(location, text, analyzer, settings);
        document.set_dark(self.is_dark);
        if matches!(document.location(), Location::Untitled) {
            let names: Vec<_> = self.iter().map(document::State::label).collect();
            let number = (1..)
                .find(|number| {
                    document.set_number(*number);
                    !names.contains(&document.label())
                })
                .unwrap_or_default();
            document.set_number(number);
        }
        self.opened += 1;
        let id = Id(self.opened);
        self.open.insert(id, document);
        self.reveal(id);
        id
    }

    /// Opens the document at `location` as [`State::open`] does, until the next one opens this way.
    /// It stays once the user changes, saves or keeps it, as one that is open already does.
    pub fn open_temporarily(
        &mut self,
        location: Location,
        text: &str,
        analyzer: &mut Analyzer,
        settings: &core::Settings,
    ) -> Id {
        let opened = self.opened;
        let id = self.open(location, text, analyzer, settings);
        if self.opened > opened
            && let Some(previous) = self.temporary.replace(id)
            && !self.is_unsaved(previous)
        {
            self.close(previous, analyzer);
        }
        id
    }

    /// Opens the documents of a project or a folder again that had these tabs, from the texts of
    /// their files. The cursor starts without a history.
    pub fn restore(
        &mut self,
        files: Vec<(Tab, String)>,
        analyzer: &mut Analyzer,
        settings: &core::Settings,
    ) {
        for (tab, text) in files {
            let _ = match tab {
                Tab::Document(location) => self.open(location, &text, analyzer, settings),
                Tab::Temporary(location) => {
                    self.open_temporarily(location, &text, analyzer, settings)
                }
                Tab::Preview | Tab::Uniforms => continue,
            };
        }
        self.history = history::State::default();
    }

    /// The open document at `location`. The untitled one is the project's shader.
    pub fn find(&self, location: &Location) -> Option<Id> {
        if matches!(location, Location::Untitled) {
            return self.main;
        }
        let (id, _) =
            self.open
                .iter()
                .find(|(_, document)| match (document.location(), location) {
                    (Location::File(open), Location::File(file)) => open.is_same_file(file),
                    (Location::Folder(open), Location::Folder(path))
                    | (Location::Generated(open), Location::Generated(path)) => open == path,
                    (
                        Location::Untitled
                        | Location::File(_)
                        | Location::Folder(_)
                        | Location::Generated(_),
                        _,
                    ) => false,
                })?;
        Some(*id)
    }

    /// The tab of the document `id`, unless nothing stores its text. The project does for its
    /// shader, wherever that came from.
    pub fn tab(&self, id: Id) -> Option<Tab> {
        if self.main == Some(id) {
            return Some(Tab::Document(Location::Untitled));
        }
        let location = self.open.get(&id)?.location();
        let is_stored = match location {
            Location::Untitled => false,
            Location::File(name) => name.is_lasting(),
            Location::Folder(_) | Location::Generated(_) => true,
        };
        is_stored.then(|| {
            if self.is_temporary(id) {
                Tab::Temporary(location.clone())
            } else {
                Tab::Document(location.clone())
            }
        })
    }

    /// Has the document `id` stay open when the next one opens temporarily.
    pub fn keep(&mut self, id: Id) {
        self.temporary.take_if(|temporary| *temporary == id);
    }

    /// Opens `shader` as the project's, in place of every open document.
    pub fn open_project(
        &mut self,
        shader: &str,
        analyzer: &mut Analyzer,
        settings: &core::Settings,
    ) {
        self.clear(analyzer);
        self.main = Some(self.open(Location::Untitled, shader, analyzer, settings));
    }

    /// Makes `id` the project's shader. The former one is no longer part of the project, so what
    /// only the project held is unsaved now. A file bulin generates can't be the shader.
    pub fn set_main(&mut self, id: Id, analyzer: &mut Analyzer) {
        if self.open.get(&id).is_none_or(document::State::is_generated) || self.main == Some(id) {
            return;
        }
        let Some(former) = self.main.replace(id) else {
            return;
        };
        let Some(document) = self.open.get_mut(&former) else {
            return;
        };
        if matches!(document.location(), Location::Untitled)
            && document.content() != core::program::DEFAULT_SOURCE
        {
            document.forgotten();
        }
        if !self.recent.contains(&former) {
            if document.is_dirty() {
                self.recent.insert(0, former);
            } else {
                self.close(former, analyzer);
            }
        }
    }

    /// Makes `id` the document the user works on and has its tab come to the front.
    pub fn reveal(&mut self, id: Id) {
        self.used(id);
        self.revealed = Some(id);
    }

    /// Shows the project's shader, whose tab may be closed.
    pub fn reveal_main(&mut self) {
        if let Some(main) = self.main {
            self.reveal(main);
        }
    }

    /// Makes `id` the document the user works on, whose tab they turned to.
    pub fn used(&mut self, id: Id) {
        if !self.open.contains_key(&id) {
            return;
        }
        let before = self.recent.last().copied();
        if before == Some(id) {
            return;
        }
        if let Some(document) = before.and_then(|before| self.open.get_mut(&before)) {
            document.close_find(Instant::now());
        }
        self.recent.retain(|open| *open != id);
        self.recent.push(id);
    }

    /// The document whose tab has to come to the front, if there is one since the last call.
    pub fn take_revealed(&mut self) -> Option<Id> {
        self.revealed.take()
    }

    /// Has the history of the cursor take in what happened since the last call.
    pub fn track(&mut self) {
        let open = &self.open;
        self.history.follow(|id| {
            let document = open.get(&id)?;
            Some((document.path(), document.snapshot()))
        });
        let jumped = std::mem::take(&mut self.jumped);
        if let Some(id) = self.recent.last()
            && let Some(document) = self.open.get(id)
        {
            self.history.observe(
                *id,
                document.path(),
                document.snapshot(),
                document.cursor(),
                jumped,
            );
        }
    }

    /// Whether the cursor was at a place `by` jumps on, or back when it is negative.
    pub fn leads(&self, by: isize) -> bool {
        self.history.leads(by)
    }

    /// Goes to the place `by` jumps on, or back when it is negative. Returns where it is when its
    /// file has to be opened again.
    pub fn go(&mut self, by: isize, analyzer: &mut Analyzer) -> Option<(Path, Span)> {
        let place = self.history.go(by)?;
        let span = Span::Bytes(place.offset..place.offset);
        match place.file {
            File::Open(id) => {
                if let Some(document) = self.open.get_mut(&id) {
                    document.select(&span, analyzer);
                }
                self.reveal(id);
                None
            }
            File::Closed(path) => Some((path, span)),
        }
    }

    /// Closes the document `id`, whatever is unsaved, and turns to the one used before it. The
    /// project's shader only loses its tab.
    pub fn close(&mut self, id: Id, analyzer: &mut Analyzer) {
        let was_active = self.recent.last() == Some(&id);
        self.recent.retain(|open| *open != id);
        if was_active {
            self.revealed = self.recent.last().copied();
        }
        self.keep(id);
        if self.main != Some(id)
            && let Some(mut document) = self.open.remove(&id)
        {
            document.detach(analyzer);
        }
    }

    /// Closes every document, whatever is unsaved.
    pub fn clear(&mut self, analyzer: &mut Analyzer) {
        for document in self.open.values_mut() {
            document.detach(analyzer);
        }
        self.open.clear();
        self.recent.clear();
        self.main = None;
        self.temporary = None;
        self.history = history::State::default();
    }

    /// Closes the folder files `path` or inside it, whatever is unsaved.
    pub fn close_within(&mut self, path: &Path, analyzer: &mut Analyzer) {
        let within: Vec<_> = self
            .open
            .iter()
            .filter(|(_, document)| {
                matches!(document.location(), Location::Folder(open)
                    if open == path || open.strip_prefix(path).is_some())
            })
            .map(|(id, _)| *id)
            .collect();
        for id in within {
            self.close(id, analyzer);
        }
    }

    /// Opens an untitled document holding the default shader.
    pub fn new_file(&mut self, analyzer: &mut Analyzer, settings: &core::Settings) {
        self.failure = None;
        let _ = self.open(
            Location::Untitled,
            core::program::DEFAULT_SOURCE,
            analyzer,
            settings,
        );
    }

    /// Lets the user pick a file to open, unless a file dialog is open.
    pub fn open_file(&mut self) -> Task<Message> {
        if self.is_busy() {
            return Task::none();
        }
        self.is_picking = true;
        self.failure = None;

        Task::perform(file::open_file(), Message::FileOpened)
    }

    pub fn update(
        &mut self,
        message: Message,
        now: Instant,
        analyzer: &mut Analyzer,
        settings: &core::Settings,
    ) -> Action<document::Instruction, Message> {
        match message {
            // The document may have closed while the message was on its way.
            Message::Document(id, message) => {
                self.with(id, |document| document.update(message, now, analyzer))
            }
            Message::FileOpened(result) => {
                self.is_picking = false;

                match result {
                    Ok((path, contents)) => {
                        let untouched = self.untouched();
                        let id = self.open(Location::File(path), &contents, analyzer, settings);
                        // The file is what the user wants to start with.
                        if let Some(untouched) = untouched {
                            self.set_main(id, analyzer);
                            self.close(untouched, analyzer);
                        }
                        Action {
                            instruction: (self.main == Some(id))
                                .then_some(document::Instruction::Changed),
                            task: Task::none(),
                        }
                    }
                    Err(file::Error::DialogClosed) => Action::none(),
                    Err(error) => {
                        self.failure = Some(format!("Could not open the shader: {error}"));
                        Action::none()
                    }
                }
            }
        }
    }

    /// Shows `span` of the file `path` that bulin generates for a project, holding `text`.
    pub fn show_generated(
        &mut self,
        path: Path,
        text: &str,
        span: &Span,
        analyzer: &mut Analyzer,
        settings: &core::Settings,
    ) {
        let id = self.open_temporarily(Location::Generated(path), text, analyzer, settings);
        if let Some(document) = self.open.get_mut(&id) {
            document.select(span, analyzer);
        }
    }

    /// Has the open files bulin generates for a project hold what `files` say.
    pub fn regenerated(&mut self, files: &[(Path, String)], analyzer: &mut Analyzer) {
        for document in self.open.values_mut() {
            let Location::Generated(path) = document.location() else {
                continue;
            };
            let text = files.iter().find(|(file, _)| file == path);
            if let Some((_, text)) = text
                && document.content() != *text
            {
                document.reported(Some(text));
                document.reload(analyzer);
            }
        }
    }

    /// How many documents are open that bulin doesn't generate.
    pub fn shaders(&self) -> usize {
        self.open
            .values()
            .filter(|document| !document.is_generated())
            .count()
    }

    /// The project's shader while it is the only one and nobody wrote it yet.
    fn untouched(&self) -> Option<Id> {
        let main = self.main?;
        let document = self.open.get(&main)?;
        (self.shaders() == 1
            && matches!(document.location(), Location::Untitled)
            && document.content() == core::program::DEFAULT_SOURCE)
            .then_some(main)
    }

    /// Does `run` to the document `id`, if it is open. Only the project's shader says that it
    /// changed.
    fn with(
        &mut self,
        id: Id,
        run: impl FnOnce(&mut document::State) -> Action<document::Instruction, document::Message>,
    ) -> Action<document::Instruction, Message> {
        let Some(document) = self.open.get_mut(&id) else {
            return Action::none();
        };
        let mut action = run(document).map(Message::Document.with(id));
        if document.is_dirty() {
            self.keep(id);
        }
        action.instruction = action.instruction.filter(|instruction| match instruction {
            document::Instruction::Changed => self.main == Some(id),
            document::Instruction::FileSaved(_) | document::Instruction::Show(_) => true,
        });
        action
    }

    /// Does `run` to the document the user works on, if there is one.
    pub fn with_active(
        &mut self,
        run: impl FnOnce(&mut document::State) -> Action<document::Instruction, document::Message>,
    ) -> Action<document::Instruction, Message> {
        match self.recent.last() {
            Some(id) => self.with(*id, run),
            None => Action::none(),
        }
    }

    /// Saves the document `id`, as [`document::State::save`] does.
    pub fn save(&mut self, id: Id) -> Action<document::Save, Message> {
        self.failure = None;
        self.keep(id);
        match self.open.get_mut(&id) {
            Some(document) => document.save().map(Message::Document.with(id)),
            None => Action::none(),
        }
    }

    /// Saves the active document where the user says.
    pub fn save_as(&mut self) -> Task<Message> {
        self.failure = None;
        self.with_active(|document| Action::task(document.save_as()))
            .task
    }

    /// Colors the code of every editor for a dark or a light window.
    pub fn set_dark(&mut self, is_dark: bool) {
        if self.is_dark == is_dark {
            return;
        }
        self.is_dark = is_dark;
        for document in self.open.values_mut() {
            document.set_dark(is_dark);
        }
    }

    /// Makes every editor follow `settings`, keeping its text.
    pub fn apply(&mut self, settings: &core::Settings, now: Instant) -> Task<Message> {
        Task::batch(self.open.iter_mut().map(|(id, document)| {
            document
                .apply(settings, now)
                .map(Message::Document.with(*id))
        }))
    }

    /// Applies an analyzer event to the documents it is about. An edit goes before a definition to
    /// show, which the user can ask for again.
    pub fn lsp(
        &mut self,
        analyzer: &mut Analyzer,
        event: client::Event,
    ) -> Option<document::Instruction> {
        let cursor = |documents: &Self| {
            let (_, document) = documents.active()?;
            Some((document.snapshot().revision(), document.cursor()))
        };
        let before = cursor(self);
        let mut editors: Vec<_> = self
            .open
            .values_mut()
            .map(document::State::editor)
            .collect();
        let definition = analyzer.receive(event, &mut editors);

        // The server moves the cursor without an edit only to show a definition.
        if let (Some((revision, from)), Some((after, to))) = (before, cursor(self))
            && revision == after
            && from != to
        {
            self.jumped = true;
        }

        let mut changed = None;
        for (id, document) in &mut self.open {
            let instruction = document.analyzed();
            if self.main == Some(*id) {
                changed = instruction;
            }
        }
        changed.or(definition.map(document::Instruction::Show))
    }

    /// Shows the definition `open` in the document it is in, if that is still open.
    pub fn jump(&mut self, open: jump::Open, analyzer: &mut Analyzer) {
        let found = self
            .open
            .iter_mut()
            .find(|(_, document)| document.doc_id() == open.doc_id());
        if let Some((id, document)) = found {
            document.jump(open, analyzer);
            let id = *id;
            self.reveal(id);
        }
    }

    /// What the editors listen to, for the documents `is_shown` says are on screen. Only with
    /// `takes_keys` do the keys of the find bar count.
    pub fn subscription(
        &self,
        is_shown: impl Fn(Id) -> bool,
        takes_keys: bool,
    ) -> Subscription<Message> {
        let shown = self.open.iter().filter(|(id, _)| is_shown(**id));
        Subscription::batch(shown.map(|(id, document)| {
            document
                .subscription(takes_keys && self.recent.last() == Some(id))
                .with(*id)
                .map(|(id, message)| Message::Document(id, message))
        }))
    }

    /// The document the user works on.
    pub fn active(&self) -> Option<(Id, &document::State)> {
        let id = *self.recent.last()?;
        Some((id, self.open.get(&id)?))
    }

    /// The open document `id`.
    pub fn get(&self, id: Id) -> Option<&document::State> {
        self.open.get(&id)
    }

    /// The documents that have a tab.
    pub fn tabs(&self) -> &[Id] {
        &self.recent
    }

    /// Whether `id` is the project's shader.
    pub fn is_main(&self, id: Id) -> bool {
        self.main == Some(id)
    }

    /// Whether `id` closes when the next document opens temporarily.
    pub fn is_temporary(&self, id: Id) -> bool {
        self.temporary == Some(id) && !self.is_unsaved(id)
    }

    /// Whether `id` has changes that only it holds. The project's shader has them in the project,
    /// unless it has a file as well.
    pub fn is_unsaved(&self, id: Id) -> bool {
        self.open.get(&id).is_some_and(|document| {
            document.is_dirty()
                && !(self.main == Some(id) && matches!(document.location(), Location::Untitled))
        })
    }

    /// The documents that would lose changes if they closed.
    pub fn unsaved(&self) -> Vec<Id> {
        self.open
            .keys()
            .copied()
            .filter(|id| self.is_unsaved(*id))
            .collect()
    }

    /// Every open document.
    pub fn iter(&self) -> impl Iterator<Item = &document::State> {
        self.open.values()
    }

    /// Every open document, to change.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut document::State> {
        self.open.values_mut()
    }

    /// The open document of the folder file `path`.
    pub fn at(&self, path: &Path) -> Option<(Id, &document::State)> {
        let (id, document) = self
            .open
            .iter()
            .find(|(_, document)| document.is_at(path))?;
        Some((*id, document))
    }

    /// The open document of the folder file `path`, to change.
    pub fn at_mut(&mut self, path: &Path) -> Option<&mut document::State> {
        self.open.values_mut().find(|document| document.is_at(path))
    }

    /// The text of the project's shader. Empty in a folder, whose files say what the preview runs.
    pub fn shader(&self) -> String {
        self.main
            .and_then(|main| self.open.get(&main))
            .map(document::State::content)
            .unwrap_or_default()
    }

    /// Whether a file dialog is open or a document is being saved outside a folder.
    pub fn is_busy(&self) -> bool {
        self.is_picking || self.open.values().any(document::State::is_saving)
    }

    /// Why the last file action failed.
    pub fn failure(&self) -> Option<&str> {
        self.failure
            .as_deref()
            .or_else(|| self.active()?.1.failure())
    }

    /// Gives the active document's editor focus.
    pub fn focus<T: Send + 'static>(&self) -> Task<T> {
        self.active()
            .map_or_else(Task::none, |(_, document)| document.focus())
    }
}

#[cfg(test)]
mod tests {
    use std::thread;
    use std::time::Duration;

    use iced::futures::{FutureExt, StreamExt};
    use matcha_iced::lsp::client::Events;

    use super::*;
    use crate::analyzer::Workspace;
    use crate::core::{Program, Settings, Uniforms};

    const BROKEN: &str = "fn f() -> i32 { return 1.0; }";

    fn typed(character: char) -> document::Message {
        document::Message::Editor(matcha_iced::Event::Editor(matcha_iced::Action::Type(
            character,
        )))
    }

    /// Opens `text` as an untitled document and types into it.
    fn edited(analyzer: &mut Analyzer) -> State {
        let mut documents = State::default();
        documents.open(Location::Untitled, "a", analyzer, &Settings::default());
        let _ =
            documents.with_active(|document| document.update(typed('x'), Instant::now(), analyzer));
        documents
    }

    fn active(documents: &State) -> &document::State {
        documents.active().expect("a document is open").1
    }

    #[test]
    fn a_cancelled_open_keeps_unsaved_changes() {
        let (mut analyzer, _events) = Analyzer::start(Workspace::Scratch);
        let mut documents = edited(&mut analyzer);

        let action = documents.update(
            Message::FileOpened(Err(file::Error::DialogClosed)),
            Instant::now(),
            &mut analyzer,
            &Settings::default(),
        );

        assert!(action.instruction.is_none());
        assert!(active(&documents).is_dirty());
        assert_eq!(active(&documents).content(), "xa");
        assert_eq!(documents.failure(), None);
    }

    #[test]
    fn a_failed_open_is_reported() {
        let (mut analyzer, _events) = Analyzer::start(Workspace::Scratch);
        let mut documents = edited(&mut analyzer);
        let error = file::Error::Io(Arc::new(std::io::Error::other("disk on fire")));

        let _ = documents.update(
            Message::FileOpened(Err(error)),
            Instant::now(),
            &mut analyzer,
            &Settings::default(),
        );

        assert!(documents.failure().is_some());
    }

    #[test]
    fn a_new_file_starts_from_a_shader_that_compiles() {
        let (mut analyzer, _events) = Analyzer::start(Workspace::Scratch);
        let mut documents = edited(&mut analyzer);

        documents.new_file(&mut analyzer, &Settings::default());

        assert!(!active(&documents).is_dirty());
        assert!(
            Program::project(active(&documents).content(), Uniforms::default(), None)
                .compile()
                .is_ok()
        );
    }

    #[test]
    fn an_opened_file_is_analyzed_in_place_of_the_previous_shader() {
        let (mut analyzer, mut events) = Analyzer::start(Workspace::Scratch);
        let mut documents = State::default();
        documents.open_project(
            core::program::DEFAULT_SOURCE,
            &mut analyzer,
            &Settings::default(),
        );

        let action = documents.update(
            Message::FileOpened(Ok((
                file::Name::from("/shaders/broken.wgsl"),
                Arc::new(BROKEN.to_owned()),
            ))),
            Instant::now(),
            &mut analyzer,
            &Settings::default(),
        );
        assert!(matches!(
            action.instruction,
            Some(document::Instruction::Changed)
        ));

        wait_for_an_error(&mut documents, &mut analyzer, &mut events);
    }

    #[test]
    fn a_closed_document_leaves_its_name_to_the_next_one() {
        let (mut analyzer, mut events) = Analyzer::start(Workspace::Scratch);
        let settings = Settings::default();
        let mut documents = State::default();
        documents.open(Location::Untitled, BROKEN, &mut analyzer, &settings);
        wait_for_an_error(&mut documents, &mut analyzer, &mut events);

        documents.clear(&mut analyzer);
        assert!(documents.active().is_none());

        // The analyzer refuses a name still in use, and then reports nothing.
        documents.open(Location::Untitled, BROKEN, &mut analyzer, &settings);
        assert_eq!(active(&documents).problems(&analyzer), Some((0, 0)));
        wait_for_an_error(&mut documents, &mut analyzer, &mut events);
    }

    #[test]
    fn a_file_opened_after_a_read_only_one_can_be_edited() {
        let (mut analyzer, _events) = Analyzer::start(Workspace::Scratch);
        let settings = Settings::default();
        let mut documents = State::default();

        let generated = Path::new(".bulin/bulin/package.wesl").unwrap();
        documents.open(Location::Folder(generated), "a", &mut analyzer, &settings);
        let _ = documents
            .with_active(|document| document.update(typed('x'), Instant::now(), &mut analyzer));
        assert_eq!(active(&documents).content(), "a");
        assert_eq!(active(&documents).label(), ".bulin/bulin/package.wesl");

        let file = file::Name::from("/shaders/b.wesl");
        documents.open(Location::File(file), "b", &mut analyzer, &settings);
        let _ = documents
            .with_active(|document| document.update(typed('x'), Instant::now(), &mut analyzer));
        assert_eq!(active(&documents).content(), "xb");
        assert!(active(&documents).is_dirty());
        assert_eq!(active(&documents).label(), "/shaders/b.wesl");
    }

    /// Applies the server's events until it reports an error in the active document, for at most
    /// 30 s.
    #[test]
    fn a_definition_close_by_is_a_jump() {
        let text = "fn f() -> f32 { return 1.0; }\nfn g() -> f32 { return f(); }\n";
        let (mut analyzer, mut events) = Analyzer::start(Workspace::Scratch);
        let mut documents = State::default();
        documents.open(
            Location::Untitled,
            text,
            &mut analyzer,
            &Settings::default(),
        );
        let place = Span::Bytes(53..53);
        let deadline = Instant::now() + Duration::from_secs(30);

        // The server answers once it knows the shader, so the user asks until then.
        while active(&documents).cursor() != 4 {
            assert!(Instant::now() < deadline, "no definition within 30 s");
            let _ = documents.with_active(|document| {
                document.select(&place, &mut analyzer);
                let action = matcha_iced::Action::GotoDefinition;
                let message = document::Message::Editor(matcha_iced::Event::Editor(action));
                document.update(message, Instant::now(), &mut analyzer)
            });
            documents.track();
            for _ in 0..20 {
                match events.next().now_or_never() {
                    Some(Some(event)) => {
                        let _ = documents.lsp(&mut analyzer, event);
                        documents.track();
                    }
                    Some(None) => panic!("the server stopped"),
                    None => thread::sleep(Duration::from_millis(10)),
                }
            }
        }

        assert!(documents.go(-1, &mut analyzer).is_none(), "it is open");
        assert_eq!(active(&documents).cursor(), 53);
    }

    fn wait_for_an_error(documents: &mut State, analyzer: &mut Analyzer, events: &mut Events) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while active(documents)
            .problems(analyzer)
            .is_none_or(|(errors, _)| errors == 0)
        {
            assert!(Instant::now() < deadline, "no error within 30 s");

            match events.next().now_or_never() {
                Some(Some(event)) => {
                    let _ = documents.lsp(analyzer, event);
                }
                Some(None) => panic!("the server stopped"),
                None => thread::sleep(Duration::from_millis(10)),
            }
        }
    }
}
