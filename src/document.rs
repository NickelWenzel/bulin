use iced::Subscription;
use iced::time::Instant;
use matcha_core::{Severity, TreeSitterDef};
use matcha_iced::keymap::Keymap;
use matcha_iced::lsp::client;
use matcha_iced::{CodeEditor, Event};

use crate::action::Action;
use crate::analyzer::Analyzer;
use crate::core;
use crate::core::folder::{Path, same_text};
use crate::file;
use crate::settings::keymap;

use iced::widget::container;
use iced::{Element, Task};

use std::sync::Arc;

pub struct State {
    location: Location,
    /// The file's path, shortened to fit a title.
    label: Option<String>,
    editor: CodeEditor,
    is_loading: bool,
    /// The text last loaded or saved, which storage holds, or `None` when the file is gone.
    base: Option<String>,
    /// Whether the editor's text differs from `base`, kept current after every change to either.
    dirty: bool,
    /// Whether edits and saves are refused, for the files bulin generates.
    read_only: bool,
    problems: Problems,
    /// Why the last file action failed, until the next one starts.
    failure: Option<String>,
}

/// What the language server found wrong with the shader.
#[derive(Default)]
struct Problems {
    errors: usize,
    warnings: usize,
}

fn wgsl_editor(source: &str, settings: &core::Settings) -> CodeEditor {
    let wesl = TreeSitterDef::new(
        tree_sitter_wesl::LANGUAGE,
        tree_sitter_wesl::HIGHLIGHTS_QUERY,
    )
    .expect("tree-sitter-wesl's highlights query compiles");

    CodeEditor::new(source)
        .language(wesl)
        .line_comment(Some("//"))
        .rename(true)
        .inlay_hints(settings.editor.inlay_hints)
        .show_whitespace(settings.editor.render_whitespace)
        .text_size(settings.editor.font_size)
        .find(settings.editor.find)
        .keymap(bindings(&settings.keybindings))
}

/// The editor's keymap for `keybindings`.
fn bindings(keybindings: &core::settings::Keybindings) -> Keymap {
    keymap::overrides(keybindings)
        .into_iter()
        .fold(Keymap::new(), |keymap, (chord, action)| match action {
            Some(action) => keymap.bind(chord, action),
            None => keymap.unbind(chord),
        })
}

/// Where the document's text comes from and goes when it is saved.
#[derive(Debug, Clone)]
pub enum Location {
    /// Nowhere yet: saving asks where.
    Untitled,
    /// A file picked in a dialog: a native file or a web upload.
    File(file::Name),
    /// A file of the open folder.
    Folder(Path),
}

#[derive(Debug, Clone)]
pub enum Message {
    Editor(Event),
    FileOpened(Result<(file::Name, Arc<String>), file::Error>),
    /// Where the file was saved, with the text saved there.
    FileSaved(Result<(file::Name, String), file::Error>),
}

pub enum Instruction {
    /// The document's text changed. A folder file never says so: the preview follows what is
    /// saved.
    Changed,
    /// Saving to a file picked in a dialog ended: it succeeded, or why not, a closed dialog
    /// included.
    FileSaved(Result<(), String>),
}

/// The folder file `path` to write with `text`, which was `base` when last loaded or saved.
pub struct Save {
    pub path: Path,
    pub text: String,
    pub base: Option<String>,
}

impl State {
    /// An empty untitled document that isn't analyzed, edited with `settings`.
    pub fn new(settings: &core::Settings) -> Self {
        Self::at(Location::Untitled, "", settings)
    }

    /// Replaces the document with the one at `location`, holding `text` as storage does, and
    /// analyzes it. bulin's own files under `.bulin/` are read-only, since bulin rewrites them.
    ///
    /// Undo brings nothing back from the previous document.
    pub fn open(
        &mut self,
        location: Location,
        text: &str,
        analyzer: &mut Analyzer,
        settings: &core::Settings,
    ) {
        self.detach(analyzer);
        *self = Self::at(location, text, settings);
        analyzer.attach(&mut self.editor, &self.location);
    }

    /// Replaces the document with an empty untitled one that isn't analyzed, for when no file is
    /// open.
    pub fn close(&mut self, analyzer: &mut Analyzer, settings: &core::Settings) {
        self.detach(analyzer);
        *self = Self::new(settings);
    }

    /// Replaces the document with an untitled one holding the default shader, unless a file
    /// dialog is open.
    pub fn new_file(&mut self, analyzer: &mut Analyzer, settings: &core::Settings) {
        if self.is_loading {
            return;
        }
        self.open(
            Location::Untitled,
            core::program::DEFAULT_SOURCE,
            analyzer,
            settings,
        );
    }

    /// Lets the user pick a file to replace the document with, unless a file dialog is open.
    pub fn open_file(&mut self) -> Task<Message> {
        if self.is_loading {
            return Task::none();
        }
        self.is_loading = true;
        self.failure = None;

        Task::perform(file::open_file(), Message::FileOpened)
    }

    /// Saves the document: a folder file through the folder, which the instruction asks for, and
    /// any other to its file, or where the user says when it has none. Does nothing while a file
    /// dialog is open or for a read-only document.
    pub fn save(&mut self) -> Action<Save, Message> {
        if self.is_loading || self.read_only {
            return Action::none();
        }
        self.failure = None;
        let file = match &self.location {
            Location::Folder(path) => {
                return Action::instruction(Save {
                    path: path.clone(),
                    text: self.content(),
                    base: self.base.clone(),
                });
            }
            Location::File(file) => Some(file.clone()),
            Location::Untitled => None,
        };
        self.is_loading = true;

        Action::task(Task::perform(
            save(file, self.content()),
            Message::FileSaved,
        ))
    }

    /// Saves the document where the user says, unless a file dialog is open.
    pub fn save_as(&mut self) -> Task<Message> {
        if self.is_loading {
            return Task::none();
        }
        self.is_loading = true;
        self.failure = None;

        Task::perform(save(None, self.content()), Message::FileSaved)
    }

    /// Undoes the last edit, unless the document is read-only.
    pub fn undo(&mut self, now: Instant, analyzer: &mut Analyzer) -> Action<Instruction, Message> {
        self.dispatch(Event::Editor(matcha_iced::Action::Undo), now, analyzer)
    }

    /// Redoes the last undone edit, unless the document is read-only.
    pub fn redo(&mut self, now: Instant, analyzer: &mut Analyzer) -> Action<Instruction, Message> {
        self.dispatch(Event::Editor(matcha_iced::Action::Redo), now, analyzer)
    }

    /// Opens the find bar, which takes focus, unless the settings turn it off.
    pub fn find(&mut self, now: Instant, analyzer: &mut Analyzer) -> Action<Instruction, Message> {
        self.dispatch(Event::OpenFind, now, analyzer)
    }

    /// Opens the find bar with its replace row, as [`State::find`] does.
    pub fn replace(
        &mut self,
        now: Instant,
        analyzer: &mut Analyzer,
    ) -> Action<Instruction, Message> {
        self.dispatch(Event::OpenReplace, now, analyzer)
    }

    /// Makes the editor follow `settings`, keeping its document.
    pub fn apply(&mut self, settings: &core::Settings, now: Instant) -> Task<Message> {
        // Turning find off leaves an open bar drawn, but closing it works either way.
        let close = if settings.editor.find {
            Task::none()
        } else {
            self.editor
                .update(Event::CloseFind, now)
                .map(Message::Editor)
        };

        self.editor.set_inlay_hints(settings.editor.inlay_hints);
        self.editor
            .set_show_whitespace(settings.editor.render_whitespace);
        self.editor.set_keymap(bindings(&settings.keybindings));
        // The text size and find have no setters; their builders only assign a field.
        self.editor = std::mem::replace(&mut self.editor, CodeEditor::new(""))
            .text_size(settings.editor.font_size)
            .find(settings.editor.find);

        close
    }

    /// Stops analyzing the shader, clearing what the analyzer reported.
    pub fn detach(&mut self, analyzer: &mut Analyzer) {
        analyzer.detach(&mut self.editor);
        self.problems = Problems::default();
    }

    /// Applies an analyzer event. Its edits, such as formatting or a rename, change the shader
    /// like typing does.
    pub fn lsp(
        &mut self,
        analyzer: &mut Analyzer,
        event: client::Event,
    ) -> Action<Instruction, Message> {
        analyzer.receive(event, &mut self.editor);

        let diagnostics = self.editor.document().diagnostics_in(0..u32::MAX);
        self.problems = diagnostics.fold(Problems::default(), |mut problems, (_, severity, _)| {
            match severity {
                Severity::Error => problems.errors += 1,
                Severity::Warning => problems.warnings += 1,
                Severity::Info | Severity::Hint => {}
            }
            problems
        });

        if self.editor.take_dirty() {
            self.check_dirty();
            self.changed(Action::none())
        } else {
            Action::none()
        }
    }

    pub fn update(
        &mut self,
        message: Message,
        now: Instant,
        analyzer: &mut Analyzer,
        settings: &core::Settings,
    ) -> Action<Instruction, Message> {
        match message {
            Message::Editor(event) => self.dispatch(event, now, analyzer),
            Message::FileOpened(result) => {
                self.is_loading = false;

                match result {
                    Ok((path, contents)) => {
                        self.open(Location::File(path), &contents, analyzer, settings);
                        Action::instruction(Instruction::Changed)
                    }
                    Err(file::Error::DialogClosed) => Action::none(),
                    Err(error) => {
                        self.failure = Some(format!("Could not open the shader: {error}"));
                        Action::none()
                    }
                }
            }
            Message::FileSaved(result) => {
                self.is_loading = false;

                let saved = match result {
                    Ok((path, text)) => {
                        let location = Location::File(path);
                        analyzer.saved(&mut self.editor, &self.location, &location);
                        self.label = match &location {
                            Location::File(path) => path.as_str().map(shorten),
                            Location::Untitled | Location::Folder(_) => None,
                        };
                        self.location = location;
                        // What was typed while the dialog was open isn't saved.
                        self.base = Some(text);
                        self.check_dirty();
                        Ok(())
                    }
                    Err(file::Error::DialogClosed) => Err(file::Error::DialogClosed.to_string()),
                    Err(error) => {
                        self.failure = Some(format!("Could not save the shader: {error}"));
                        Err(error.to_string())
                    }
                };

                Action::instruction(Instruction::FileSaved(saved))
            }
        }
    }

    /// Takes in that the folder file `path` was saved with `text`, when it is still this
    /// document.
    pub fn saved(&mut self, path: &Path, text: &str) {
        // A read-only document saves nothing, so a write to its file is bulin's and reaches it as
        // a change on disk.
        if !self.is_at(path) || self.read_only {
            return;
        }
        self.base = Some(text.to_owned());
        self.check_dirty();
    }

    /// Replaces the text of the folder file `path`, which this document holds without unsaved
    /// changes, with what storage now holds. The replacement can be undone like an edit.
    pub fn reloaded(&mut self, path: &Path, text: &str, analyzer: &mut Analyzer) {
        if !self.is_at(path) {
            return;
        }
        self.editor.load(text, None);
        analyzer.sync(&mut self.editor);
        self.editor.take_dirty();
        self.base = Some(text.to_owned());
        self.check_dirty();
    }

    /// Notes that storage holds `text` for the folder file `path`, `None` when the file is gone,
    /// while the editor keeps its own text.
    pub fn disk_changed(&mut self, path: &Path, text: Option<&str>) {
        if !self.is_at(path) {
            return;
        }
        self.base = text.map(str::to_owned);
        self.check_dirty();
    }

    /// Follows the folder file or directory `from` moving to `to`, when this document is `from` or
    /// lies in it: it takes the new path and is analyzed under it, keeping its text, its unsaved
    /// changes and what Undo brings back.
    pub fn moved(&mut self, from: &Path, to: &Path, analyzer: &mut Analyzer) {
        let Location::Folder(path) = &self.location else {
            return;
        };
        let after = if path == from {
            to.clone()
        } else if let Some(rest) = path.strip_prefix(from) {
            Path::in_dir(Some(to), rest)
                .expect("invariant: a path's segments stay valid under another directory")
        } else {
            return;
        };
        let before = std::mem::replace(&mut self.location, Location::Folder(after.clone()));
        self.label = Some(shorten(after.as_str()));
        analyzer.moved(&mut self.editor, &before, &self.location);
    }

    pub fn location(&self) -> &Location {
        &self.location
    }

    /// The text last loaded or saved, `None` when the file is gone.
    pub fn base(&self) -> Option<&str> {
        self.base.as_deref()
    }

    /// Whether the editor holds changes storage doesn't.
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// What the analyzer says about the shader: its error and warning counts while it runs.
    pub fn status(&self, analyzer: &Analyzer) -> String {
        match analyzer.status() {
            client::Status::Starting | client::Status::Restarting { .. } => {
                "wgsl-analyzer: starting…".to_owned()
            }
            client::Status::Running => match self.problems {
                Problems {
                    errors: 0,
                    warnings: 0,
                } => "no problems".to_owned(),
                Problems { errors, warnings } => format!(
                    "{errors} {}, {warnings} {}",
                    if errors == 1 { "error" } else { "errors" },
                    if warnings == 1 { "warning" } else { "warnings" },
                ),
            },
            client::Status::Stopped(_) => match analyzer.failure() {
                Some(failure) => format!("wgsl-analyzer: unavailable, {failure}"),
                None => "wgsl-analyzer: unavailable".to_owned(),
            },
        }
    }

    /// How many errors and warnings the analyzer found, while it runs.
    pub fn problems(&self, analyzer: &Analyzer) -> Option<(usize, usize)> {
        matches!(analyzer.status(), client::Status::Running)
            .then_some((self.problems.errors, self.problems.warnings))
    }

    pub fn view(&self) -> Element<'_, Message> {
        container(self.editor.view().map(Message::Editor))
            .padding(10)
            .into()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        self.editor.subscription().map(Message::Editor)
    }

    /// The shader's file for a title.
    pub fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("New file")
    }

    /// Why the last file action failed.
    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    /// Whether a file dialog is open.
    pub fn is_loading(&self) -> bool {
        self.is_loading
    }

    pub fn content(&self) -> String {
        self.editor.document().text().into_owned()
    }

    /// The document at `location`, holding `text` as storage does, not analyzed yet.
    fn at(location: Location, text: &str, settings: &core::Settings) -> Self {
        let (label, read_only) = match &location {
            Location::Untitled => (None, false),
            Location::File(file) => (file.as_str().map(shorten), false),
            Location::Folder(path) => (
                Some(shorten(path.as_str())),
                path.as_str().starts_with(".bulin/"),
            ),
        };
        Self {
            location,
            label,
            editor: wgsl_editor(text, settings),
            is_loading: false,
            base: Some(text.to_owned()),
            dirty: false,
            read_only,
            problems: Problems::default(),
            failure: None,
        }
    }

    /// Applies an editor event and tells the analyzer what it changed. A read-only document
    /// refuses the events that edit.
    fn dispatch(
        &mut self,
        event: Event,
        now: Instant,
        analyzer: &mut Analyzer,
    ) -> Action<Instruction, Message> {
        if self.read_only && edits(&event) {
            return Action::none();
        }
        let action = Action::task(self.editor.update(event, now).map(Message::Editor));
        analyzer.sync(&mut self.editor);

        if self.editor.take_dirty() {
            self.check_dirty();
            self.changed(action)
        } else {
            action
        }
    }

    /// Whether this document is the folder file `path`.
    fn is_at(&self, path: &Path) -> bool {
        matches!(&self.location, Location::Folder(at) if at == path)
    }

    /// Recomputes `dirty` from the editor's text and `base`.
    fn check_dirty(&mut self) {
        self.dirty = self
            .base
            .as_deref()
            .is_none_or(|base| !same_text(base, &self.editor.document().text()));
    }

    /// `action`, telling the parent the text changed unless this is a folder file, whose changes
    /// reach the preview when they are saved.
    fn changed(&self, action: Action<Instruction, Message>) -> Action<Instruction, Message> {
        match self.location {
            Location::Folder(_) => action,
            Location::Untitled | Location::File(_) => action.with_instruction(Instruction::Changed),
        }
    }
}

/// Writes `text` to `file`, or to a file the user picks, returning where with the text.
async fn save(file: Option<file::Name>, text: String) -> Result<(file::Name, String), file::Error> {
    let name = file::save_file(file, "shader.wesl", text.clone()).await?;
    Ok((name, text))
}

/// Whether `event` changes the text, which a read-only document refuses.
fn edits(event: &Event) -> bool {
    use matcha_iced::Action;

    match event {
        Event::Editor(action) => match action {
            Action::Type(_)
            | Action::Backspace
            | Action::Delete
            | Action::DeleteWordBack
            | Action::DeleteWordForward
            | Action::Enter
            | Action::Tab
            | Action::Outdent
            | Action::ToggleComment
            | Action::DeleteLine
            | Action::InsertLine { .. }
            | Action::Cut
            | Action::Paste { .. }
            | Action::Undo
            | Action::Redo
            | Action::MoveLine { .. }
            | Action::CopyLine { .. }
            | Action::PopupAccept
            | Action::PopupClickAccept(_)
            | Action::Rename
            | Action::Format
            | Action::InlayInsert { .. } => true,
            Action::Move { .. }
            | Action::PlaceCaret(_)
            | Action::DragSelect { .. }
            | Action::AddCaret(_)
            | Action::AddNextOccurrence
            | Action::RemoveNewestCaret
            | Action::SelectAllOccurrences
            | Action::AddCaretVertical { .. }
            | Action::JumpToBracket
            | Action::ExpandSelection
            | Action::ShrinkSelection
            | Action::Collapse
            | Action::SelectAll
            | Action::ColumnSelect(_)
            | Action::ColumnDrag { .. }
            | Action::ViewportChanged(_)
            | Action::PopupUp
            | Action::PopupDown
            | Action::PopupDismiss
            | Action::TriggerCompletion
            | Action::SnippetTab
            | Action::SnippetTabPrev
            | Action::SnippetCancel
            | Action::SignatureClose
            | Action::NextDiagnostic { .. }
            | Action::GotoDefinition
            | Action::HoverQuery(_)
            | Action::HoverDismiss
            | Action::ToggleFold { .. }
            | Action::FoldAtCarets { .. }
            | Action::Wake(_)
            | Action::InlayHover { .. }
            | Action::InlayJump { .. } => false,
        },
        Event::ReplaceOne | Event::ReplaceAll | Event::SubmitRename => true,
        Event::HighlightSweep
        | Event::OpenFind
        | Event::OpenReplace
        | Event::CloseFind
        | Event::FindQuery(_)
        | Event::ToggleCase
        | Event::ToggleWholeWord
        | Event::ToggleRegex
        | Event::ToggleFindInSelection
        | Event::FindNext
        | Event::FindPrev
        | Event::FindSelectAll
        | Event::ToggleReplace
        | Event::ReplaceText(_)
        | Event::TogglePreserveCase
        | Event::RenameText(_)
        | Event::CycleFocus { .. }
        | Event::PointerDown
        | Event::Focused { .. } => false,
        // `Event` is non-exhaustive, so an event matcha adds later can't be told apart and is
        // refused, in case it edits.
        _ => true,
    }
}

/// `path` cut to its last 40 characters when it is longer than 60.
fn shorten(path: &str) -> String {
    let length = path.chars().count();
    if length > 60 {
        let tail: String = path.chars().skip(length - 40).collect();
        format!("...{tail}")
    } else {
        path.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::thread;
    use std::time::Duration;

    use iced::futures::{FutureExt, StreamExt};
    use iced::time::Instant;
    use matcha_iced::lsp::client::Events;

    use super::{Instruction, Location, Message, State, shorten};
    use crate::analyzer::{Analyzer, Workspace};
    use crate::core::folder::Path;
    use crate::core::{Program, Settings, Uniforms};
    use crate::file;

    #[test]
    fn a_cancelled_open_keeps_unsaved_changes() {
        let (mut analyzer, _events) = Analyzer::start(Workspace::Scratch);
        let mut document = State::new(&Settings::default());
        document.dirty = true;

        let action = document.update(
            Message::FileOpened(Err(file::Error::DialogClosed)),
            Instant::now(),
            &mut analyzer,
            &Settings::default(),
        );

        assert!(action.instruction.is_none());
        assert!(document.dirty);
        assert_eq!(document.failure(), None);
    }

    #[test]
    fn a_failed_open_is_reported() {
        let (mut analyzer, _events) = Analyzer::start(Workspace::Scratch);
        let mut document = State::new(&Settings::default());
        let error = file::Error::Io(Arc::new(std::io::Error::other("disk on fire")));

        let _ = document.update(
            Message::FileOpened(Err(error)),
            Instant::now(),
            &mut analyzer,
            &Settings::default(),
        );

        assert!(document.failure().is_some());
    }

    #[test]
    fn a_new_file_starts_from_a_shader_that_compiles() {
        let (mut analyzer, _events) = Analyzer::start(Workspace::Scratch);
        let mut document = State::new(&Settings::default());
        document.dirty = true;

        document.new_file(&mut analyzer, &Settings::default());

        assert!(!document.dirty);
        assert!(
            Program::project(document.content(), Uniforms::default(), None)
                .compile()
                .is_ok()
        );
    }

    #[test]
    fn typing_in_a_folder_file_marks_it_dirty_without_changing_the_preview() {
        let (mut analyzer, _events) = Analyzer::start(Workspace::Scratch);
        let mut document = State::new(&Settings::default());
        document.open(
            Location::Folder(Path::new("main.wesl").unwrap()),
            "a",
            &mut analyzer,
            &Settings::default(),
        );
        let typed = Message::Editor(matcha_iced::Event::Editor(matcha_iced::Action::Type('x')));

        let action = document.update(typed, Instant::now(), &mut analyzer, &Settings::default());
        assert!(action.instruction.is_none());
        assert!(document.is_dirty());
        assert_eq!(document.label(), "main.wesl");

        let _ = document.undo(Instant::now(), &mut analyzer);
        assert!(!document.is_dirty());
    }

    #[test]
    fn long_paths_are_shortened_between_characters() {
        let path = format!("/home/{}/document.wesl", "Übungsaufgaben".repeat(5));

        let short = shorten(&path);

        assert!(short.starts_with("..."));
        assert_eq!(short.chars().count(), 43);
        assert!(short.ends_with("document.wesl"));
    }

    #[test]
    fn an_opened_file_is_analyzed_in_place_of_the_previous_shader() {
        let (mut analyzer, mut events) = Analyzer::start(Workspace::Scratch);
        let mut document = State::new(&Settings::default());
        document.open(
            Location::Untitled,
            "fn f() -> i32 { return 1; }",
            &mut analyzer,
            &Settings::default(),
        );

        let opened = Ok((
            file::Name::from("/shaders/broken.wgsl"),
            Arc::new("fn f() -> i32 { return 1.0; }".to_owned()),
        ));
        let action = document.update(
            Message::FileOpened(opened),
            Instant::now(),
            &mut analyzer,
            &Settings::default(),
        );
        assert!(matches!(action.instruction, Some(Instruction::Changed)));

        wait_for_an_error(&mut document, &mut analyzer, &mut events);
    }

    #[test]
    fn a_closed_document_leaves_its_name_to_the_next_one() {
        let (mut analyzer, mut events) = Analyzer::start(Workspace::Scratch);
        let settings = Settings::default();
        let broken = "fn f() -> i32 { return 1.0; }";
        let mut closed = State::new(&settings);
        closed.open(Location::Untitled, broken, &mut analyzer, &settings);
        wait_for_an_error(&mut closed, &mut analyzer, &mut events);

        closed.close(&mut analyzer, &settings);
        assert_eq!(closed.content(), "");
        assert!(!closed.is_dirty());
        assert_eq!(closed.problems.errors, 0);

        // The analyzer refuses a name still in use, and then reports nothing.
        let mut next = State::new(&settings);
        next.open(Location::Untitled, broken, &mut analyzer, &settings);
        wait_for_an_error(&mut next, &mut analyzer, &mut events);
    }

    #[test]
    fn a_file_opened_after_a_read_only_one_can_be_edited() {
        let (mut analyzer, _events) = Analyzer::start(Workspace::Scratch);
        let settings = Settings::default();
        let mut document = State::new(&settings);
        let typed = Message::Editor(matcha_iced::Event::Editor(matcha_iced::Action::Type('x')));

        let generated = Path::new(".bulin/bulin/package.wesl").unwrap();
        document.open(Location::Folder(generated), "a", &mut analyzer, &settings);
        let _ = document.update(typed.clone(), Instant::now(), &mut analyzer, &settings);
        assert_eq!(document.content(), "a");
        assert_eq!(document.label(), ".bulin/bulin/package.wesl");

        let file = file::Name::from("/shaders/b.wesl");
        document.open(Location::File(file), "b", &mut analyzer, &settings);
        let action = document.update(typed, Instant::now(), &mut analyzer, &settings);
        assert!(matches!(action.instruction, Some(Instruction::Changed)));
        assert_eq!(document.content(), "xb");
        assert!(document.is_dirty());
        assert_eq!(document.label(), "/shaders/b.wesl");
    }

    /// Applies the server's events until it reports an error in `document`, for at most 30 s.
    fn wait_for_an_error(document: &mut State, analyzer: &mut Analyzer, events: &mut Events) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while document.problems.errors == 0 {
            assert!(Instant::now() < deadline, "no error within 30 s");

            match events.next().now_or_never() {
                Some(Some(event)) => {
                    let _ = document.lsp(analyzer, event);
                }
                Some(None) => panic!("the server stopped"),
                None => thread::sleep(Duration::from_millis(10)),
            }
        }
    }
}
