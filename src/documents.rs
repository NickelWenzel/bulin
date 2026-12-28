//! The open documents: which there are and which one the user works on.

use std::collections::BTreeMap;
use std::sync::Arc;

use iced::time::Instant;
use iced::{Function, Subscription, Task};
use matcha_iced::lsp::client;

use crate::action::Action;
use crate::analyzer::Analyzer;
use crate::core::{self, folder::Path};
use crate::document::{self, Location};
use crate::file;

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
    /// The document the user works on, `None` when none is open.
    active: Option<Id>,
    /// The document that wants its tab in front, since it was opened or asked for.
    revealed: Option<Id>,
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
    /// Opens the document at `location`, holding `text` as storage does, in place of the open ones.
    pub fn open(
        &mut self,
        location: Location,
        text: &str,
        analyzer: &mut Analyzer,
        settings: &core::Settings,
    ) {
        self.clear(analyzer);
        self.opened += 1;
        let id = Id(self.opened);
        let document = document::State::open(location, text, analyzer, settings);
        self.open.insert(id, document);
        self.reveal(id);
    }

    /// Makes `id` the document the user works on and has its tab come to the front.
    pub fn reveal(&mut self, id: Id) {
        self.active = Some(id);
        self.revealed = Some(id);
    }

    /// Makes `id` the document the user works on, whose tab they turned to.
    pub fn used(&mut self, id: Id) {
        if self.open.contains_key(&id) {
            self.active = Some(id);
        }
    }

    /// The document whose tab has to come to the front, if there is one since the last call.
    pub fn take_revealed(&mut self) -> Option<Id> {
        self.revealed.take()
    }

    /// Closes every document, whatever is unsaved.
    pub fn clear(&mut self, analyzer: &mut Analyzer) {
        for document in self.open.values_mut() {
            document.detach(analyzer);
        }
        self.open.clear();
        self.active = None;
    }

    /// Closes the folder files `path` or inside it, whatever is unsaved.
    pub fn close_within(&mut self, path: &Path, analyzer: &mut Analyzer) {
        self.open.retain(|_, document| {
            let is_within = matches!(document.location(), Location::Folder(open)
                if open == path || open.strip_prefix(path).is_some());
            if is_within {
                document.detach(analyzer);
            }
            !is_within
        });
        self.active = self.active.filter(|id| self.open.contains_key(id));
    }

    /// Opens an untitled document holding the default shader.
    pub fn new_file(&mut self, analyzer: &mut Analyzer, settings: &core::Settings) {
        self.failure = None;
        self.open(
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
            Message::Document(id, message) => match self.open.get_mut(&id) {
                Some(document) => document
                    .update(message, now, analyzer)
                    .map(Message::Document.with(id)),
                None => Action::none(),
            },
            Message::FileOpened(result) => {
                self.is_picking = false;

                match result {
                    Ok((path, contents)) => {
                        self.open(Location::File(path), &contents, analyzer, settings);
                        Action::instruction(document::Instruction::Changed)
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

    /// Does `run` to the document the user works on, if there is one.
    pub fn with_active<I>(
        &mut self,
        run: impl FnOnce(&mut document::State) -> Action<I, document::Message>,
    ) -> Action<I, Message> {
        match self
            .active
            .and_then(|id| Some((id, self.open.get_mut(&id)?)))
        {
            Some((id, document)) => run(document).map(Message::Document.with(id)),
            None => Action::none(),
        }
    }

    /// Saves the active document, as [`document::State::save`] does.
    pub fn save(&mut self) -> Action<document::Save, Message> {
        self.failure = None;
        self.with_active(document::State::save)
    }

    /// Saves the active document where the user says.
    pub fn save_as(&mut self) -> Task<Message> {
        self.failure = None;
        self.with_active(|document| Action::<(), _>::task(document.save_as()))
            .task
    }

    /// Makes every editor follow `settings`, keeping its text.
    pub fn apply(&mut self, settings: &core::Settings, now: Instant) -> Task<Message> {
        Task::batch(self.open.iter_mut().map(|(id, document)| {
            document
                .apply(settings, now)
                .map(Message::Document.with(*id))
        }))
    }

    /// Applies an analyzer event to the documents it is about.
    pub fn lsp(
        &mut self,
        analyzer: &mut Analyzer,
        event: client::Event,
    ) -> Option<document::Instruction> {
        let mut editors: Vec<_> = self
            .open
            .values_mut()
            .map(document::State::editor)
            .collect();
        analyzer.receive(event, &mut editors);

        // Every document takes in what the event did to it, whatever the others say.
        let instructions: Vec<_> = self
            .open
            .values_mut()
            .filter_map(document::State::analyzed)
            .collect();
        instructions.into_iter().next()
    }

    /// What the editors listen to, for the documents `is_shown` says are on screen.
    pub fn subscription(&self, is_shown: impl Fn(Id) -> bool) -> Subscription<Message> {
        let shown = self.open.iter().filter(|(id, _)| is_shown(**id));
        Subscription::batch(shown.map(|(id, document)| {
            document
                .subscription(self.active == Some(*id))
                .with(*id)
                .map(|(id, message)| Message::Document(id, message))
        }))
    }

    /// The document the user works on.
    pub fn active(&self) -> Option<(Id, &document::State)> {
        let id = self.active?;
        Some((id, self.open.get(&id)?))
    }

    /// The open document `id`.
    pub fn get(&self, id: Id) -> Option<&document::State> {
        self.open.get(&id)
    }

    /// The documents that have a tab.
    pub fn tabs(&self) -> Vec<Id> {
        self.open.keys().copied().collect()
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
    pub fn at(&self, path: &Path) -> Option<&document::State> {
        self.open.values().find(|document| document.is_at(path))
    }

    /// The open document of the folder file `path`, to change.
    pub fn at_mut(&mut self, path: &Path) -> Option<&mut document::State> {
        self.open.values_mut().find(|document| document.is_at(path))
    }

    /// The text of the project's shader. Empty in a folder, whose files say what the preview runs.
    pub fn shader(&self) -> String {
        self.active()
            .map(|(_, document)| document.content())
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
        let sound = "fn f() -> i32 { return 1; }";
        documents.open(
            Location::Untitled,
            sound,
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
        let action = documents
            .with_active(|document| document.update(typed('x'), Instant::now(), &mut analyzer));
        assert!(matches!(
            action.instruction,
            Some(document::Instruction::Changed)
        ));
        assert_eq!(active(&documents).content(), "xb");
        assert!(active(&documents).is_dirty());
        assert_eq!(active(&documents).label(), "/shaders/b.wesl");
    }

    /// Applies the server's events until it reports an error in the active document, for at most
    /// 30 s.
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
