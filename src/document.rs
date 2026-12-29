use iced::Subscription;
use iced::advanced::widget::{operate, operation};
use iced::time::Instant;
use matcha_core::{DocId, Severity, Snapshot, TreeSitterDef};
use matcha_iced::keymap::Keymap;
use matcha_iced::lsp::client;
use matcha_iced::lsp::update::jump;
use matcha_iced::{CodeEditor, Event};
use serde::{Deserialize, Serialize};

use crate::action::Action;
use crate::analyzer::{Analyzer, Definition, Span};
use crate::control::cycle::cycle;
use crate::core;
use crate::core::folder::{Path, same_text};
use crate::file;
use crate::settings::keymap;
use crate::theme;

use iced::widget::container;
use iced::{Element, Task, widget};

/// One open document: its editor and how its text differs from what storage holds.
pub struct State {
    /// Names the editor's widget, so focus can be given to this document.
    widget: widget::Id,
    location: Location,
    /// The file's path, shortened to fit a title.
    label: Option<String>,
    editor: CodeEditor,
    /// The container of the editor and its find bar.
    area: widget::Id,
    /// Whether the document is being saved, its dialog included.
    is_saving: bool,
    /// The text last loaded or saved, which storage holds, or `None` when the file is gone.
    base: Option<String>,
    /// What storage last reported for a folder file, `None` when the file is gone. It differs from
    /// `base` while the user hasn't been asked about a change yet.
    disk: Option<String>,
    /// Whether the editor's text differs from `base`, kept current after every change to either.
    dirty: bool,
    /// Whether edits and saves are refused, for the files bulin generates.
    read_only: bool,
    problems: Problems,
    /// The text the find bar looked for last, which it forgets when it closes.
    sought: Option<String>,
    /// Why the last save failed, until the next one starts.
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
        .inlay_hints(settings.editor.inlay_hints)
        .show_whitespace(settings.editor.render_whitespace)
        .minimap(settings.editor.minimap)
        .text_size(settings.editor.font_size)
        .find(settings.editor.find)
        .keymap(bindings(&settings.keybindings))
        .style(theme::editor)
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
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Location {
    /// Nowhere yet: saving asks where.
    Untitled,
    /// A file picked in a dialog: a native file or a web upload.
    File(file::Name),
    /// A file of the open folder.
    Folder(Path),
    /// A file bulin generates, shown in a project, which has no folder to hold it.
    Generated(Path),
}

#[derive(Debug, Clone)]
pub enum Message {
    Editor(Event),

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
    /// The user asked for a definition that is in another file.
    Show(Definition),
}

/// The folder file `path` to write with `text`, which was `base` when last loaded or saved.
pub struct Save {
    pub path: Path,
    pub text: String,
    pub base: Option<String>,
}

impl State {
    /// The document at `location`, holding `text` as storage does, edited with `settings` and
    /// analyzed. bulin's own files under `.bulin/` are read-only, since bulin rewrites them.
    pub fn open(
        location: Location,
        text: &str,
        analyzer: &mut Analyzer,
        settings: &core::Settings,
    ) -> Self {
        let (label, read_only) = match &location {
            Location::Untitled => (None, false),
            Location::File(file) => (file.as_str().map(shorten), false),
            Location::Folder(path) => (
                Some(shorten(path.as_str())),
                path.as_str().starts_with(".bulin/"),
            ),
            Location::Generated(path) => (Some(shorten(path.as_str())), true),
        };
        let widget = widget::Id::unique();
        let mut editor = wgsl_editor(text, settings).id(widget.clone());
        analyzer.attach(&mut editor, &location);
        Self {
            widget,
            location,
            label,
            editor,
            area: widget::Id::unique(),
            is_saving: false,
            base: Some(text.to_owned()),
            disk: Some(text.to_owned()),
            dirty: false,
            read_only,
            problems: Problems::default(),
            sought: None,
            failure: None,
        }
    }

    /// Saves the document: a folder file through the folder, which the instruction asks for, and
    /// any other to its file, or where the user says when it has none. Does nothing while a save
    /// runs or for a read-only document.
    pub fn save(&mut self) -> Action<Save, Message> {
        if self.is_saving || self.read_only {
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
            Location::Untitled | Location::Generated(_) => None,
        };
        self.is_saving = true;

        Action::task(Task::perform(
            save(file, self.content()),
            Message::FileSaved,
        ))
    }

    /// Saves the document where the user says, unless a save runs or it is read-only.
    pub fn save_as(&mut self) -> Task<Message> {
        if self.is_saving || self.read_only {
            return Task::none();
        }
        self.is_saving = true;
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

    /// Does `action` in the editor, unless it edits and the document is read-only.
    pub fn run(
        &mut self,
        action: matcha_iced::Action,
        now: Instant,
        analyzer: &mut Analyzer,
    ) -> Action<Instruction, Message> {
        self.dispatch(Event::Editor(action), now, analyzer)
    }

    /// Comments out the lines the selections touch, unless the document is read-only.
    pub fn comment(
        &mut self,
        now: Instant,
        analyzer: &mut Analyzer,
    ) -> Action<Instruction, Message> {
        self.dispatch(Event::Editor(matcha_iced::Action::Comment), now, analyzer)
    }

    /// Removes one comment from each line the selections touch, unless the document is read-only.
    pub fn uncomment(
        &mut self,
        now: Instant,
        analyzer: &mut Analyzer,
    ) -> Action<Instruction, Message> {
        self.dispatch(Event::Editor(matcha_iced::Action::Uncomment), now, analyzer)
    }

    /// Opens the find bar, which takes focus, unless the settings turn it off.
    pub fn find(&mut self, now: Instant, analyzer: &mut Analyzer) -> Action<Instruction, Message> {
        self.dispatch(Event::OpenFind, now, analyzer)
    }

    /// Selects the next match of the find bar, or the previous one without `is_forward`. A closed bar
    /// opens for it with what it looked for last. Only when there is nothing to look for does it
    /// take focus.
    pub fn step(
        &mut self,
        is_forward: bool,
        now: Instant,
        analyzer: &mut Analyzer,
    ) -> Action<Instruction, Message> {
        if self.editor.document().find_query().is_none() {
            let sought = self.sought.clone();
            let opened = self.dispatch(Event::OpenFind, now, analyzer);
            if let Some(sought) = sought {
                let _ = self.dispatch(Event::FindQuery(sought), now, analyzer);
            }
            if self.editor.document().find_query().is_none() {
                return opened;
            }
            // The bar expects the focus that it doesn't get.
            let unfocused = Event::Focused {
                field: matcha_iced::code_editor::Field::Find,
                on: false,
            };
            let _ = self.dispatch(unfocused, now, analyzer);
        }
        let step = if is_forward {
            Event::FindNext
        } else {
            Event::FindPrev
        };
        self.dispatch(step, now, analyzer)
    }

    /// Opens the find bar with its replace row, as [`State::find`] does.
    pub fn replace(
        &mut self,
        now: Instant,
        analyzer: &mut Analyzer,
    ) -> Action<Instruction, Message> {
        self.dispatch(Event::OpenReplace, now, analyzer)
    }

    /// Colors the code for a dark or a light window.
    pub fn set_dark(&mut self, is_dark: bool) {
        self.editor.set_theme(theme::syntax(is_dark));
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
        self.editor.set_minimap(settings.editor.minimap);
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

    /// The editor, for the analyzer to apply an event to. [`State::analyzed`] takes in the outcome.
    pub fn editor(&mut self) -> &mut CodeEditor {
        &mut self.editor
    }

    /// What the analyzer calls this document.
    pub fn doc_id(&self) -> DocId {
        self.editor.document().doc_id()
    }

    /// Takes in what an analyzer event did to the editor. Its edits, such as formatting or a rename,
    /// change the shader like typing does.
    pub fn analyzed(&mut self) -> Option<Instruction> {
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
            self.changed(Action::<_, Message>::none()).instruction
        } else {
            None
        }
    }

    pub fn update(
        &mut self,
        message: Message,
        now: Instant,
        analyzer: &mut Analyzer,
    ) -> Action<Instruction, Message> {
        match message {
            // Wherever the focus is, matcha would move it to the next input of the window, which is
            // often an editor, where the next Tab indents. This walks the find bar's inputs only.
            Message::Editor(Event::CycleFocus { back }) => {
                let cycle = operation::scope(self.area.clone(), cycle(self.widget.clone(), back));
                // The bar looks up which of its inputs is focused after a press.
                Action::task(operate(cycle).chain(Task::done(Message::Editor(Event::PointerDown))))
            }
            Message::Editor(event) => self.dispatch(event, now, analyzer),
            Message::FileSaved(result) => {
                self.is_saving = false;

                let saved = match result {
                    Ok((path, text)) => {
                        let location = Location::File(path);
                        analyzer.saved(&mut self.editor, &self.location, &location);
                        self.label = match &location {
                            Location::File(path) => path.as_str().map(shorten),
                            Location::Untitled | Location::Folder(_) | Location::Generated(_) => {
                                None
                            }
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

    /// Takes in that the folder saved this file with `text`.
    pub fn saved(&mut self, text: &str) {
        self.disk = Some(text.to_owned());
        // A read-only document saves nothing, so a write to its file is bulin's and reaches it as
        // a change on disk.
        if self.read_only {
            return;
        }
        self.base = Some(text.to_owned());
        self.check_dirty();
    }

    /// Notes that storage now holds `text` for this folder file, `None` when the file is gone,
    /// which leaves the document alone until it reloads or keeps its text.
    pub fn reported(&mut self, text: Option<&str>) {
        self.disk = text.map(str::to_owned);
    }

    /// Replaces the text of this folder file with what storage holds, if it holds anything. The
    /// replacement can be undone like an edit.
    pub fn reload(&mut self, analyzer: &mut Analyzer) {
        let Some(text) = self.disk.clone() else {
            return;
        };
        self.editor.load(text.as_str(), None);
        let _ = analyzer.sync(&mut self.editor);
        self.editor.take_dirty();
        self.base = Some(text);
        self.check_dirty();
    }

    /// Whether this is a file bulin generates, shown in a project.
    pub fn is_generated(&self) -> bool {
        matches!(self.location, Location::Generated(_))
    }

    /// Takes in that nothing stores the text any more, so it is unsaved from now on.
    pub fn forgotten(&mut self) {
        self.disk = None;
        self.keep();
    }

    /// Closes the find bar or the rename field. Their inputs have the same names in every editor,
    /// so only one document may show them.
    pub fn close_find(&mut self, now: Instant) {
        // The editor would ask for focus, which goes to another document.
        let _ = self.editor.update(Event::CloseFind, now);
    }

    /// Keeps the editor's text over what storage holds, so the next save overwrites it.
    pub fn keep(&mut self) {
        self.base = self.disk.clone();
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

    /// What storage last reported for this folder file, `None` when the file is gone.
    pub fn disk(&self) -> Option<&str> {
        self.disk.as_deref()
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
            .id(self.area.clone())
            .padding(10)
            .into()
    }

    /// What the editor listens to. Its find keys reach it wherever focus is, so only the document
    /// the user works on, which `is_active` says, takes more than the frames that finish its
    /// highlighting.
    pub fn subscription(&self, is_active: bool) -> Subscription<Message> {
        let events = self.editor.subscription();
        if is_active {
            events.map(Message::Editor)
        } else {
            events.filter_map(|event| {
                matches!(event, Event::HighlightSweep).then_some(Message::Editor(event))
            })
        }
    }

    /// The name of the shader's file.
    pub fn name(&self) -> &str {
        match &self.location {
            Location::Untitled => None,
            Location::File(file) => file.file_name(),
            Location::Folder(path) | Location::Generated(path) => Some(path.name()),
        }
        .unwrap_or(self.label())
    }

    /// The directory the shader's file is in, when it has one.
    pub fn directory(&self) -> Option<&str> {
        let path = match &self.location {
            Location::Untitled => None,
            Location::File(file) => file.as_str(),
            Location::Folder(path) | Location::Generated(path) => Some(path.as_str()),
        }?;
        let directory = path
            .strip_suffix(self.name())?
            .trim_end_matches(['/', '\\']);
        directory
            .rsplit(['/', '\\'])
            .next()
            .filter(|name| !name.is_empty())
    }

    /// Numbers this document among those without a file, so they can be told apart.
    pub fn set_number(&mut self, number: usize) {
        self.label = (number > 1).then(|| format!("New file {number}"));
    }

    /// The shader's file for a title.
    pub fn label(&self) -> &str {
        self.label.as_deref().unwrap_or("New file")
    }

    /// Why the last save failed.
    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    /// Whether the document is being saved, its dialog included.
    pub fn is_saving(&self) -> bool {
        self.is_saving
    }

    /// Gives the editor focus.
    pub fn focus<T: Send + 'static>(&self) -> Task<T> {
        widget::operation::focus(self.widget.clone())
    }

    /// The text the user selected last.
    #[cfg(test)]
    pub fn selected(&self) -> String {
        let range = self.editor.selection();
        self.content()[range.start as usize..range.end as usize].to_owned()
    }

    /// The document's text as it is now.
    pub fn snapshot(&self) -> Snapshot {
        self.editor.document().snapshot()
    }

    /// The byte the cursor is at, the newest one when there are several.
    pub fn cursor(&self) -> u32 {
        self.editor.document().selections().newest().head()
    }

    /// The path that opens this document again once it is closed.
    pub fn path(&self) -> Option<&Path> {
        match &self.location {
            Location::Untitled | Location::File(_) => None,
            Location::Folder(path) | Location::Generated(path) => Some(path),
        }
    }

    /// Selects `span` and scrolls to it.
    pub fn select(&mut self, span: &Span, analyzer: &mut Analyzer) {
        let range = span.of(&self.editor.document().text());
        self.editor.select(range);
        let _ = analyzer.sync(&mut self.editor);
    }

    /// Selects the definition `open`, which is in this document, and scrolls to it.
    pub fn jump(&mut self, open: jump::Open, analyzer: &mut Analyzer) {
        analyzer.jump(&mut self.editor, open);
    }

    pub fn content(&self) -> String {
        self.editor.document().text().into_owned()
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
        let definition = analyzer.sync(&mut self.editor);
        if let Some(query) = self.editor.document().find_query()
            && self.sought.as_ref() != Some(&query.text)
        {
            self.sought = Some(query.text.clone());
        }

        if self.editor.take_dirty() {
            self.check_dirty();
            self.changed(action)
        } else if let Some(definition) = definition {
            action.with_instruction(Instruction::Show(definition))
        } else {
            action
        }
    }

    /// Whether this document is the folder file `path`.
    pub fn is_at(&self, path: &Path) -> bool {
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
            Location::Folder(_) | Location::Generated(_) => action,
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
            | Action::Comment
            | Action::Uncomment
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
            | Action::MinimapResized(_)
            | Action::MinimapRowsChanged(_)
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
    use iced::time::Instant;

    use super::{Location, Message, State, shorten};
    use crate::analyzer::{Analyzer, Workspace};
    use crate::core::Settings;
    use crate::core::folder::Path;

    #[test]
    fn typing_in_a_folder_file_marks_it_dirty_without_changing_the_preview() {
        let (mut analyzer, _events) = Analyzer::start(Workspace::Scratch);
        let mut document = State::open(
            Location::Folder(Path::new("main.wesl").unwrap()),
            "a",
            &mut analyzer,
            &Settings::default(),
        );
        let typed = Message::Editor(matcha_iced::Event::Editor(matcha_iced::Action::Type('x')));

        let action = document.update(typed, Instant::now(), &mut analyzer);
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
}
