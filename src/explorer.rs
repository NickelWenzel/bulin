//! The sidebar listing an open folder: directories expand when clicked and are listed only then,
//! and files open as the document. A context menu creates, renames and deletes files and
//! directories and chooses the main file, and the arrow keys walk the entries.

use std::collections::BTreeMap;

use iced::advanced::text::Position;
use iced::advanced::widget::operate;
use iced::advanced::widget::operation::focusable;
use iced::keyboard::{self, key};
use iced::widget::{
    self, button, column, container, mouse_area, operation, row, rule, scrollable, space, text,
    text_input,
};
use iced::{Center, Element, Fill, Font, Subscription, Task, Theme, border, font, padding};

use crate::action::Action;
use crate::control::context::context;
use crate::control::icon::{self, icon};
use crate::control::item::{item, separator};
use crate::control::outside::outside;
use crate::control::reveal::reveal;
use crate::core::folder::{Change, Entry, Kind, Path};
use crate::theme;

/// The height of each entry's row.
const ROW_HEIGHT: f32 = 22.0;

/// How far each level of directories is indented.
const INDENT: f32 = 8.0;

/// The space before an entry's icon, which holds a directory's chevron.
const CHEVRON: f32 = 18.0;

/// The space an entry's icon takes before its name.
const ICON: f32 = 20.0;

/// The name a new file starts with: `.wesl`, since the language server flags imports in `.wgsl`
/// files.
const UNTITLED: &str = "untitled.wesl";

/// The input a name is typed in.
const INPUT: &str = "explorer-name";

/// The scrollable holding the entries' rows.
const ROWS: &str = "explorer-rows";

pub struct State {
    /// The listing of each expanded directory, keyed by the directory with `None` for the folder
    /// itself, and `None` while it is being listed. A directory without a key is collapsed.
    listings: BTreeMap<Option<Path>, Option<Vec<Entry>>>,
    /// The name being typed, while one is.
    editing: Option<Edit>,
    /// Why the name submitted last can't be used, until it is edited.
    problem: Option<String>,
    /// What the open context menu is for, while one is open.
    menu: Option<Target>,
    /// The entry clicked or reached with the arrow keys last, which the keys act on. It may be gone or hidden by now.
    selected: Option<Path>,
    /// Whether the last press was on the explorer, so it takes the keys no widget does.
    focused: bool,
}

/// What a context menu is for.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// The folder itself.
    Folder,
    Entry(Entry),
}

/// A name being typed for a new entry or an existing one.
enum Edit {
    /// A new file or directory in `parent`, `None` being the folder itself.
    New {
        parent: Option<Path>,
        kind: Kind,
        name: String,
    },
    /// A new name for `from`, in the same directory.
    Rename { from: Path, name: String },
}

#[derive(Debug, Clone)]
pub enum Message {
    /// Expand or collapse a directory.
    Toggle(Path),
    Open(Path),
    SetMain(Path),
    /// Start naming a new file in the directory, `None` being the folder itself.
    NewFile(Option<Path>),
    /// Start naming a new directory in the directory, `None` being the folder itself.
    NewFolder(Option<Path>),
    /// Start renaming the file or directory.
    Rename(Path),
    Delete(Path),
    /// The name typed so far.
    Edited(String),
    Submit,
    Cancel,
    /// The user pressed a button outside the input, which submits a name they typed and cancels
    /// one that doesn't work.
    Left,
    OpenMenu(Target),
    CloseMenu,
    /// Start renaming the selected entry.
    RenameSelected,
    DeleteSelected,
    /// Select the entry above the selected one.
    Previous,
    /// Select the entry below the selected one.
    Next,
    First,
    Last,
    /// Expand the selected directory, or select its first entry when it is expanded already.
    Enter,
    /// Collapse the selected directory, or select the directory holding the selected entry.
    Leave,
    /// Do what a click on the selected entry does.
    Activate,
    /// The user pressed a button outside the explorer.
    Blurred,
}

pub enum Instruction {
    /// Show the file, which the user clicked.
    Open(Path),
    /// Open the file to stay.
    Keep(Path),
    /// Make the file the main file.
    SetMain(Path),
    /// List the directory, which now shows as expanded.
    Expand(Path),
    /// Create an empty file or directory.
    Create { path: Path, kind: Kind },
    /// Move the file or directory `from` to `to`.
    Rename { from: Path, to: Path },
    /// Delete the file or directory, once the user confirms.
    Delete(Path),
}

impl State {
    /// An explorer whose folder is being listed.
    pub fn new() -> Self {
        Self {
            listings: BTreeMap::from([(None, None)]),
            editing: None,
            problem: None,
            menu: None,
            selected: None,
            focused: false,
        }
    }

    pub fn update(&mut self, message: Message) -> Action<Instruction, Message> {
        // Whatever the user does next, the menu had its turn. Leaving the input can arrive after the
        // same press opened a menu.
        if !matches!(message, Message::Left) {
            self.menu = None;
        }

        match message {
            Message::Toggle(dir) => self.toggle(dir),
            Message::Open(path) => self.open(path),
            Message::SetMain(path) => Action::instruction(Instruction::SetMain(path)),
            Message::NewFile(parent) => self.create(parent, Kind::File, UNTITLED),
            Message::NewFolder(parent) => self.create(parent, Kind::Dir, ""),
            Message::Rename(from) => self.rename(from),
            Message::Delete(path) => Action::instruction(Instruction::Delete(path)),
            Message::Edited(typed) => {
                if let Some(Edit::New { name, .. } | Edit::Rename { name, .. }) = &mut self.editing
                {
                    *name = typed;
                }
                self.problem = None;
                Action::none()
            }
            Message::Submit => self.submit(),
            Message::Cancel => {
                self.stop_editing();
                Action::none()
            }
            Message::Left => {
                let untouched =
                    matches!(&self.editing, Some(Edit::New { name, .. }) if name == UNTITLED);
                let action = if untouched {
                    Action::none()
                } else {
                    self.submit()
                };
                self.stop_editing();
                action
            }
            Message::OpenMenu(target) => {
                self.menu = Some(target);
                self.focused = true;
                Action::none()
            }
            Message::CloseMenu => Action::none(),
            Message::RenameSelected => match self.changeable() {
                Some(path) => self.rename(path),
                None => Action::none(),
            },
            Message::DeleteSelected => match self.changeable() {
                Some(path) => Action::instruction(Instruction::Delete(path)),
                None => Action::none(),
            },
            Message::Previous => self.go(self
                .position()
                .map_or(0, |position| position.saturating_sub(1))),
            Message::Next => self.go(self.position().map_or(0, |position| position + 1)),
            Message::First => self.go(0),
            Message::Last => self.go(usize::MAX),
            Message::Enter => match self.current() {
                Some(Entry {
                    kind: Kind::Dir,
                    path,
                }) => match self.listings.get(&Some(path.clone())) {
                    None => self.expand(path),
                    Some(Some(entries)) if !entries.is_empty() => {
                        self.go(self.position().map_or(0, |position| position + 1))
                    }
                    Some(_) => Action::none(),
                },
                Some(Entry {
                    kind: Kind::File, ..
                })
                | None => Action::none(),
            },
            Message::Leave => {
                let Some(Entry { path, .. }) = self.current() else {
                    return Action::none();
                };
                if self.listings.contains_key(&Some(path.clone())) {
                    self.collapse(&path);
                    return Action::none();
                }
                let parent = path.parent();
                let position = self
                    .shown(None)
                    .iter()
                    .position(|entry| Some(&entry.path) == parent.as_ref());
                match position {
                    Some(position) => self.go(position),
                    None => Action::none(),
                }
            }
            Message::Activate => match self.current() {
                Some(Entry {
                    kind: Kind::Dir,
                    path,
                }) => self.toggle(path),
                Some(Entry {
                    kind: Kind::File,
                    path,
                }) => Action::instruction(Instruction::Keep(path)),
                None => Action::none(),
            },
            Message::Blurred => {
                self.blur();
                Action::none()
            }
        }
    }

    /// Takes in the listing of `dir`, `None` being the folder, unless it was collapsed since.
    pub fn listed(&mut self, dir: Option<Path>, entries: Vec<Entry>) {
        if let Some(listing) = self.listings.get_mut(&dir) {
            *listing = Some(entries);
        }
    }

    /// Shows the new entry `path` of the given `kind` when its directory is expanded.
    pub fn created(&mut self, path: Path, kind: Kind) {
        if let Some(Some(entries)) = self.listings.get_mut(&path.parent()) {
            insert(entries, Entry { kind, path });
        }
    }

    /// Brings the expanded listings in line with `change`. A new file appears in the deepest
    /// listed directory holding it, as itself or as the directory leading to it.
    pub fn changed(&mut self, change: &Change) {
        match change {
            Change::Changed { path, .. } => {
                let mut child = path.clone();
                loop {
                    let parent = child.parent();
                    match self.listings.get_mut(&parent) {
                        Some(Some(entries)) => {
                            let kind = if child == *path {
                                Kind::File
                            } else {
                                Kind::Dir
                            };
                            insert(entries, Entry { kind, path: child });
                            return;
                        }
                        // The listing on its way shows the file already.
                        Some(None) => return,
                        None => match parent {
                            Some(parent) => child = parent,
                            None => return,
                        },
                    }
                }
            }
            Change::Removed(path) => {
                if let Some(Some(entries)) = self.listings.get_mut(&path.parent()) {
                    entries.retain(|entry| entry.path != *path);
                }
                self.collapse(path);
            }
        }
    }

    /// The listing of `dir`, `None` being the folder itself, when it is expanded and listed.
    #[cfg(test)]
    pub fn listing(&self, dir: Option<&Path>) -> Option<&[Entry]> {
        self.listings.get(&dir.cloned())?.as_deref()
    }

    /// The sidebar of the folder `name`, highlighting `document`, the open file, and marking
    /// `main`, the main file.
    pub fn view<'a>(
        &'a self,
        name: &'a str,
        document: Option<&Path>,
        main: Option<&Path>,
    ) -> Element<'a, Message> {
        let place = self.place();
        let header = container(
            row![
                text(name)
                    .size(theme::SMALL)
                    .font(Font {
                        weight: font::Weight::Bold,
                        ..Font::DEFAULT
                    })
                    .width(Fill)
                    .wrapping(text::Wrapping::None)
                    .ellipsis(text::Ellipsis::End),
                icon::button(
                    icon::NEW_FILE,
                    "New File",
                    Some(Message::NewFile(place.clone()))
                ),
                icon::button(
                    icon::NEW_FOLDER,
                    "New Folder",
                    Some(Message::NewFolder(place))
                ),
            ]
            .align_y(Center),
        )
        .padding([2, 8]);

        let mut rows = Vec::new();
        if let Some(Edit::New { parent: None, .. }) = &self.editing {
            rows.push(self.input(0));
        }
        self.rows(None, 0, document, main, &mut rows);

        let sidebar = container(column![
            header,
            scrollable(column(rows))
                .id(widget::Id::new(ROWS))
                .spacing(0)
                .height(Fill)
        ])
        .width(Fill)
        .height(Fill)
        .style(theme::panel);
        // A row takes the presses on itself, so what arrives here is on none.
        let sidebar = mouse_area(sidebar).on_right_press(Message::OpenMenu(Target::Folder));
        let sidebar = context(
            sidebar,
            self.menu.as_ref().map(|target| menu(target, main)),
            Message::CloseMenu,
        );

        if self.focused {
            outside(sidebar, Message::Blurred).into()
        } else {
            sidebar.into()
        }
    }

    /// The keys that act on the explorer: Escape gives up the name being typed, and while the
    /// explorer has the focus, the arrow keys, Home, End and Enter walk its entries, F2 renames the
    /// selected one and Delete deletes it.
    pub fn subscription(&self) -> Subscription<Message> {
        // Neither the input nor the rest of the window captures these keys, so they arrive here.
        if self.editing.is_some() {
            keyboard::listen().filter_map(|event| match event {
                keyboard::Event::KeyPressed {
                    key: keyboard::Key::Named(key::Named::Escape),
                    ..
                } => Some(Message::Cancel),
                _ => None,
            })
        } else if self.focused && self.menu.is_none() {
            keyboard::listen().filter_map(|event| match event {
                // A key with a modifier is a shortcut of something else.
                keyboard::Event::KeyPressed {
                    key: keyboard::Key::Named(key),
                    modifiers,
                    repeat,
                    ..
                } if modifiers.is_empty() => match key {
                    key::Named::ArrowUp => Some(Message::Previous),
                    key::Named::ArrowDown => Some(Message::Next),
                    key::Named::ArrowRight => Some(Message::Enter),
                    key::Named::ArrowLeft => Some(Message::Leave),
                    key::Named::Home => Some(Message::First),
                    key::Named::End => Some(Message::Last),
                    // Held down, it would keep expanding and collapsing a directory.
                    key::Named::Enter if !repeat => Some(Message::Activate),
                    key::Named::F2 => Some(Message::RenameSelected),
                    key::Named::Delete => Some(Message::DeleteSelected),
                    _ => None,
                },
                _ => None,
            })
        } else {
            Subscription::none()
        }
    }

    /// Gives the explorer the keys, on the row of the file `open` when it shows. Otherwise the
    /// selected entry stays, or the first one becomes it. A name being typed keeps them.
    pub fn focus(&mut self, open: Option<&Path>) -> Task<Message> {
        if self.editing.is_some() {
            return Task::none();
        }
        self.menu = None;
        self.focused = true;
        let shown = self.shown(None);
        let position = shown
            .iter()
            .position(|entry| Some(&entry.path) == open)
            .or(self.position())
            .unwrap_or(0);
        // The editor would otherwise keep taking the keys.
        Task::batch([operate(focusable::unfocus()), self.go(position).task])
    }

    /// The directory a new entry goes in: the selected one, or the one the selected file is in.
    fn place(&self) -> Option<Path> {
        match self.current() {
            Some(Entry {
                kind: Kind::Dir,
                path,
            }) => Some(path),
            Some(Entry {
                kind: Kind::File,
                path,
            }) => path.parent(),
            None => None,
        }
        .filter(|place| !is_generated(place))
    }

    /// Starts naming a new entry of the given `kind`, returning the directory to list for it.
    pub fn start(&mut self, kind: Kind) -> (Option<Path>, Task<Message>) {
        self.menu = None;
        let name = match kind {
            Kind::File => UNTITLED,
            Kind::Dir => "",
        };
        let action = self.create(self.place(), kind, name);
        let dir = match action.instruction {
            Some(Instruction::Expand(dir)) => Some(dir),
            Some(_) | None => None,
        };
        (dir, action.task)
    }

    /// Whether it has the keys.
    pub fn is_focused(&self) -> bool {
        self.focused
    }

    /// Whether a name is being typed.
    pub fn is_editing(&self) -> bool {
        self.editing.is_some()
    }

    /// Takes in that it doesn't show any more, which gives up the name being typed.
    pub fn hide(&mut self) {
        self.stop_editing();
        self.menu = None;
        self.focused = false;
    }

    /// Takes in that the keys go to something else.
    pub fn blur(&mut self) {
        self.focused = false;
    }

    /// Makes the entry `path` the one the keys act on.
    fn select(&mut self, path: &Path) {
        self.selected = Some(path.clone());
        self.focused = true;
    }

    /// Selects `dir` and expands or collapses it.
    fn toggle(&mut self, dir: Path) -> Action<Instruction, Message> {
        self.select(&dir);
        if self.listings.contains_key(&Some(dir.clone())) {
            self.collapse(&dir);
            Action::none()
        } else {
            self.expand(dir)
        }
    }

    /// Selects the file `path` and opens it.
    fn open(&mut self, path: Path) -> Action<Instruction, Message> {
        self.select(&path);
        Action::instruction(Instruction::Open(path))
    }

    /// The entries of `dir`, `None` being the folder itself, and of the expanded directories in
    /// it, in the order of their rows.
    fn shown(&self, dir: Option<&Path>) -> Vec<&Entry> {
        let Some(Some(entries)) = self.listings.get(&dir.cloned()) else {
            return Vec::new();
        };
        entries
            .iter()
            .flat_map(|entry| std::iter::once(entry).chain(self.shown(Some(&entry.path))))
            .collect()
    }

    /// Which of the shown entries is the selected one.
    fn position(&self) -> Option<usize> {
        let selected = self.selected.as_ref()?;
        self.shown(None)
            .iter()
            .position(|entry| entry.path == *selected)
    }

    /// The selected entry when it shows.
    fn current(&self) -> Option<Entry> {
        self.shown(None).get(self.position()?).copied().cloned()
    }

    /// Selects the shown entry at `position`, or the last one when there are fewer, and scrolls to
    /// it.
    fn go(&mut self, position: usize) -> Action<Instruction, Message> {
        let shown = self.shown(None);
        let position = position.min(shown.len().saturating_sub(1));
        let Some(path) = shown.get(position).map(|entry| entry.path.clone()) else {
            return Action::none();
        };
        self.select(&path);
        Action::task(operate(reveal(
            widget::Id::new(ROWS),
            position as f32 * ROW_HEIGHT,
            ROW_HEIGHT,
        )))
    }

    /// The selected entry when it shows and isn't bulin's own.
    fn changeable(&self) -> Option<Path> {
        let path = self.current()?.path;
        (!is_generated(&path)).then_some(path)
    }

    /// Shows `dir` as expanded and asks for its listing.
    fn expand(&mut self, dir: Path) -> Action<Instruction, Message> {
        self.listings.insert(Some(dir.clone()), None);
        Action::instruction(Instruction::Expand(dir))
    }

    /// Starts naming a new entry of `parent`, which expands to show it.
    fn create(
        &mut self,
        parent: Option<Path>,
        kind: Kind,
        name: &str,
    ) -> Action<Instruction, Message> {
        let expanded = match &parent {
            Some(dir) if !self.listings.contains_key(&parent) => self.expand(dir.clone()),
            Some(_) | None => Action::none(),
        };
        let edited = self.edit(Edit::New {
            parent,
            kind,
            name: name.to_owned(),
        });
        Action {
            instruction: expanded.instruction,
            task: edited.task,
        }
    }

    /// Starts typing a new name for `from`.
    fn rename(&mut self, from: Path) -> Action<Instruction, Message> {
        let name = from.name().to_owned();
        self.edit(Edit::Rename { from, name })
    }

    /// Asks for what the typed name is for, or says why it can't be used and keeps the input.
    fn submit(&mut self) -> Action<Instruction, Message> {
        let Some(edit) = &self.editing else {
            return Action::none();
        };
        let (parent, name) = match edit {
            Edit::New { parent, name, .. } => (parent.clone(), name),
            Edit::Rename { from, name } => (from.parent(), name),
        };
        let path = match named(parent.as_ref(), name) {
            Ok(path) => path,
            Err(problem) => {
                self.problem = Some(problem);
                return Action::none();
            }
        };
        let instruction = match self.editing.take() {
            Some(Edit::New { kind, .. }) => Some(Instruction::Create { path, kind }),
            // The same name moves nothing.
            Some(Edit::Rename { from, .. }) if from == path => None,
            Some(Edit::Rename { from, .. }) => {
                self.selected = Some(path.clone());
                Some(Instruction::Rename { from, to: path })
            }
            None => None,
        };
        Action {
            instruction,
            task: Task::none(),
        }
    }

    fn stop_editing(&mut self) {
        self.editing = None;
        self.problem = None;
    }

    /// Starts typing the name `edit` holds, in a focused input with the name's stem selected.
    fn edit(&mut self, edit: Edit) -> Action<Instruction, Message> {
        let name = match &edit {
            Edit::New { name, .. } | Edit::Rename { name, .. } => name,
        };
        let stem = match name.rsplit_once('.') {
            Some((stem, _)) if !stem.is_empty() => stem.len(),
            Some(_) | None => name.len(),
        };
        self.editing = Some(edit);
        self.problem = None;

        let id = widget::Id::new(INPUT);
        let start = Position { line: 0, index: 0 };
        let end = Position {
            line: 0,
            index: stem,
        };
        Action::task(operation::focus(id.clone()).chain(operation::select_range(id, start, end)))
    }

    /// Drops the listings of `dir` and of every directory under it.
    fn collapse(&mut self, dir: &Path) {
        self.listings.retain(|listed, _| {
            listed
                .as_ref()
                .is_none_or(|listed| listed != dir && listed.strip_prefix(dir).is_none())
        });
    }

    /// Appends to `rows` a row for each entry of `dir`, indented `depth` levels, followed by the
    /// rows of each expanded directory among them.
    fn rows<'a>(
        &'a self,
        dir: Option<&Path>,
        depth: u16,
        document: Option<&Path>,
        main: Option<&Path>,
        rows: &mut Vec<Element<'a, Message>>,
    ) {
        let Some(Some(entries)) = self.listings.get(&dir.cloned()) else {
            return;
        };

        for entry in entries {
            if matches!(&self.editing, Some(Edit::Rename { from, .. }) if *from == entry.path) {
                rows.push(self.input(depth));
            } else {
                rows.push(self.entry(entry, depth, document, main));
            }
            if entry.kind == Kind::Dir {
                if matches!(&self.editing, Some(Edit::New { parent: Some(parent), .. }) if *parent == entry.path)
                {
                    rows.push(self.input(depth + 1));
                }
                self.rows(Some(&entry.path), depth + 1, document, main, rows);
            }
        }
    }

    /// The row of `entry`, indented `depth` levels.
    fn entry<'a>(
        &self,
        entry: &'a Entry,
        depth: u16,
        document: Option<&Path>,
        main: Option<&Path>,
    ) -> Element<'a, Message> {
        let path = &entry.path;
        let (marker, on_press): (Element<'a, Message>, Message) = match entry.kind {
            Kind::Dir => (
                chevron(self.listings.contains_key(&Some(path.clone()))),
                Message::Toggle(path.clone()),
            ),
            Kind::File => (
                space::horizontal().width(CHEVRON).into(),
                Message::Open(path.clone()),
            ),
        };
        let glyph = match entry.kind {
            Kind::Dir if self.listings.contains_key(&Some(path.clone())) => icon::FOLDER_OPENED,
            Kind::Dir => icon::FOLDER,
            Kind::File => icon::file(path.name()),
        };
        let name = text(path.name())
            .size(theme::BODY)
            .width(Fill)
            .wrapping(text::Wrapping::None)
            .ellipsis(text::Ellipsis::End);
        let role =
            (main == Some(path)).then(|| icon::hint(icon(icon::STAR).size(14), "Main shader"));

        let selected = self.focused && self.selected.as_ref() == Some(path);
        let open = document == Some(path);
        let targeted = matches!(&self.menu, Some(Target::Entry(target)) if target == entry);
        // bulin writes these files itself, so they stand back.
        let generated = is_generated(path);
        let row = button(
            row![guides(depth), marker, icon(glyph).width(ICON), name]
                .push(role)
                .align_y(Center),
        )
        .padding([0, 8])
        .width(Fill)
        .height(ROW_HEIGHT)
        .style(move |theme: &Theme, status| {
            let palette = theme.palette();
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let background = if selected {
                Some(palette.primary.weak)
            } else if open {
                Some(palette.background.strong)
            } else if hovered {
                Some(palette.background.weak)
            } else {
                None
            };
            let text = background.map_or(palette.background.base.text, |pair| pair.text);
            button::Style {
                background: background.map(|pair| pair.color.into()),
                text_color: if generated {
                    text.scale_alpha(0.6)
                } else {
                    text
                },
                border: if targeted {
                    border::color(palette.primary.base.color).width(1)
                } else {
                    border::Border::default()
                },
                ..button::Style::default()
            }
        })
        .on_press(on_press);

        mouse_area(row)
            .on_right_press(Message::OpenMenu(Target::Entry(entry.clone())))
            .into()
    }

    /// The input for the name being typed, indented `depth` levels, with why the last one
    /// submitted can't be used.
    fn input(&self, depth: u16) -> Element<'_, Message> {
        let name = match &self.editing {
            Some(Edit::New { name, .. } | Edit::Rename { name, .. }) => name.as_str(),
            None => "",
        };
        let valid = self.problem.is_none();
        let field = text_input("Name", name)
            .id(widget::Id::new(INPUT))
            .on_input(Message::Edited)
            .on_submit(Message::Submit)
            .size(theme::BODY)
            .padding([1, 3])
            .style(theme::input(valid));
        let problem = self.problem.as_deref().map(|problem| {
            container(text(problem).size(theme::SMALL).style(text::danger)).padding([2, 4])
        });

        row![
            guides(depth),
            space::horizontal().width(CHEVRON + ICON - 4.0),
            outside(column![field].push(problem), Message::Left)
        ]
        .padding([0, 8])
        .into()
    }
}

/// The arrow before a directory: down when it is `expanded`, right when it isn't.
fn chevron<'a>(expanded: bool) -> Element<'a, Message> {
    icon(if expanded {
        icon::CHEVRON_DOWN
    } else {
        icon::CHEVRON_RIGHT
    })
    .width(CHEVRON)
    .into()
}

/// The lines leading from an entry `depth` levels down to the directories holding it.
fn guides<'a>(depth: u16) -> Element<'a, Message> {
    row((0..depth).map(|_| {
        // Each line runs down from the middle of its directory's chevron.
        container(rule::vertical(1).style(rule::weak))
            .padding(padding::left(6))
            .width(INDENT)
            .height(ROW_HEIGHT)
            .into()
    }))
    .into()
}

/// The context menu for `target`. What can't be done to it is disabled.
fn menu<'a>(target: &Target, main: Option<&Path>) -> Element<'a, Message> {
    let (parent, entry) = match target {
        Target::Folder => (None, None),
        Target::Entry(entry) => match entry.kind {
            Kind::Dir => (Some(entry.path.clone()), Some(entry)),
            Kind::File => (entry.path.parent(), Some(entry)),
        },
    };
    let creatable = !parent.as_ref().is_some_and(is_generated);
    let create = column![
        item(
            None,
            "New File…",
            String::new(),
            creatable.then(|| Message::NewFile(parent.clone()))
        ),
        item(
            None,
            "New Folder…",
            String::new(),
            creatable.then(|| Message::NewFolder(parent.clone()))
        ),
    ];
    let role = entry.filter(|entry| entry.kind == Kind::File).map(|entry| {
        let other = main != Some(&entry.path);
        column![
            item(
                None,
                "Set as Main",
                String::new(),
                other.then(|| Message::SetMain(entry.path.clone()))
            ),
            separator(),
        ]
    });
    let change = entry.map(|entry| {
        let changeable = !is_generated(&entry.path);
        column![
            separator(),
            item(
                None,
                "Rename…",
                "F2".to_owned(),
                changeable.then(|| Message::Rename(entry.path.clone()))
            ),
            item(
                None,
                "Delete",
                "Delete".to_owned(),
                changeable.then(|| Message::Delete(entry.path.clone()))
            ),
        ]
    });

    column![]
        .push(role)
        .push(create)
        .push(change)
        .width(200)
        .padding(4)
        .into()
}

/// The entry `name` of the directory `parent`, `None` being the folder itself, or why `name` can't
/// be one.
fn named(parent: Option<&Path>, name: &str) -> Result<Path, String> {
    if name.is_empty() {
        return Err("A name can't be empty.".to_owned());
    }
    if name.contains('/') {
        return Err(format!("`{name}` contains `/`, but a name is one entry."));
    }
    Path::in_dir(parent, name).map_err(|error| format!("That name doesn't work: {error}."))
}

/// Puts `entry` into the sorted listing `entries`, unless it lists the path already.
fn insert(entries: &mut Vec<Entry>, entry: Entry) {
    if !entries.iter().any(|listed| listed.path == entry.path) {
        let at = entries.partition_point(|listed| *listed < entry);
        entries.insert(at, entry);
    }
}

/// Whether `path` is bulin's `.bulin/` directory or lies in it.
fn is_generated(path: &Path) -> bool {
    path.as_str().split('/').next() == Some(".bulin")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(text: &str) -> Path {
        Path::new(text).unwrap()
    }

    fn entry(kind: Kind, file: &str) -> Entry {
        Entry {
            kind,
            path: path(file),
        }
    }

    #[test]
    fn a_listing_arriving_after_collapse_is_dropped() {
        let mut state = State::new();
        state.listed(None, vec![entry(Kind::Dir, "sub")]);

        assert!(matches!(
            state.update(Message::Toggle(path("sub"))).instruction,
            Some(Instruction::Expand(dir)) if dir == path("sub")
        ));
        assert!(
            state
                .update(Message::Toggle(path("sub")))
                .instruction
                .is_none()
        );
        state.listed(Some(path("sub")), vec![entry(Kind::File, "sub/a.wesl")]);

        assert!(!state.listings.contains_key(&Some(path("sub"))));
        assert!(matches!(
            state.update(Message::Toggle(path("sub"))).instruction,
            Some(Instruction::Expand(_))
        ));
        state.listed(Some(path("sub")), vec![entry(Kind::File, "sub/a.wesl")]);
        assert_eq!(
            state.listing(Some(&path("sub"))),
            Some(&[entry(Kind::File, "sub/a.wesl")][..])
        );
    }

    #[test]
    fn an_invalid_name_keeps_the_input_open() {
        let mut state = State::new();
        let _ = state.update(Message::NewFile(Some(path("dir"))));
        assert!(matches!(&state.editing, Some(Edit::New { name, .. }) if name == UNTITLED));

        for name in ["a/b", "..", ""] {
            let _ = state.update(Message::Edited(name.to_owned()));
            assert!(
                state.update(Message::Submit).instruction.is_none(),
                "{name}"
            );
            assert!(state.editing.is_some(), "{name}");
            assert!(state.problem.is_some(), "{name}");
        }

        let _ = state.update(Message::Edited("x.wesl".to_owned()));
        assert!(state.problem.is_none());
        assert!(matches!(
            state.update(Message::Submit).instruction,
            Some(Instruction::Create { path: created, kind: Kind::File }) if created == path("dir/x.wesl")
        ));
        assert!(state.editing.is_none());
    }

    #[test]
    fn renaming_keeps_the_directory() {
        let mut state = State::new();
        let _ = state.update(Message::Rename(path("dir/a.wesl")));
        assert!(
            state.update(Message::Submit).instruction.is_none(),
            "the same name"
        );
        assert!(state.editing.is_none());

        let _ = state.update(Message::Rename(path("dir/a.wesl")));
        let _ = state.update(Message::Edited("b.wesl".to_owned()));
        assert!(matches!(
            state.update(Message::Submit).instruction,
            Some(Instruction::Rename { from, to }) if from == path("dir/a.wesl") && to == path("dir/b.wesl")
        ));
    }

    #[test]
    fn changes_update_expanded_listings() {
        let mut state = State::new();
        state.listed(None, vec![entry(Kind::File, "a.wesl")]);

        state.changed(&Change::Changed {
            path: path("x/y.wesl"),
            text: Some("y".to_owned()),
        });
        assert_eq!(
            state.listing(None),
            Some(&[entry(Kind::Dir, "x"), entry(Kind::File, "a.wesl")][..])
        );

        let _ = state.update(Message::Toggle(path("x")));
        state.listed(Some(path("x")), vec![entry(Kind::File, "x/y.wesl")]);
        state.changed(&Change::Changed {
            path: path("x/z.md"),
            text: None,
        });
        assert_eq!(
            state.listing(Some(&path("x"))),
            Some(&[entry(Kind::File, "x/y.wesl"), entry(Kind::File, "x/z.md")][..])
        );

        state.changed(&Change::Removed(path("x")));
        assert_eq!(
            state.listing(None),
            Some(&[entry(Kind::File, "a.wesl")][..])
        );
        assert!(!state.listings.contains_key(&Some(path("x"))));
    }

    #[test]
    fn naming_a_new_entry_expands_its_directory() {
        let mut state = State::new();
        state.listed(None, vec![entry(Kind::Dir, "sub")]);
        let target = Target::Entry(entry(Kind::Dir, "sub"));

        let _ = state.update(Message::OpenMenu(target.clone()));
        assert_eq!(state.menu, Some(target));
        assert!(matches!(
            state.update(Message::NewFile(Some(path("sub")))).instruction,
            Some(Instruction::Expand(dir)) if dir == path("sub")
        ));
        assert_eq!(state.menu, None, "the menu closes");
        assert!(state.editing.is_some());

        assert!(
            state
                .update(Message::NewFolder(Some(path("sub"))))
                .instruction
                .is_none(),
            "it is expanded already"
        );
    }

    #[test]
    fn leaving_the_input_submits_only_a_typed_name_that_works() {
        let mut state = State::new();
        for (start, typed) in [
            (Message::NewFile(None), None),
            (Message::NewFolder(None), None),
            (Message::NewFile(None), Some("a/b")),
            (Message::Rename(path("a.wesl")), None),
            (Message::Rename(path("a.wesl")), Some("")),
        ] {
            let _ = state.update(start.clone());
            if let Some(typed) = typed {
                let _ = state.update(Message::Edited(typed.to_owned()));
            }
            assert!(
                state.update(Message::Left).instruction.is_none(),
                "{start:?} {typed:?}"
            );
            assert!(state.editing.is_none() && state.problem.is_none());
        }

        let _ = state.update(Message::NewFile(None));
        let _ = state.update(Message::OpenMenu(Target::Folder));
        let _ = state.update(Message::Left);
        assert_eq!(state.menu, Some(Target::Folder), "the press opened it");

        let _ = state.update(Message::Rename(path("a.wesl")));
        let _ = state.update(Message::Edited("b.wesl".to_owned()));
        assert!(matches!(
            state.update(Message::Left).instruction,
            Some(Instruction::Rename { to, .. }) if to == path("b.wesl")
        ));
    }

    #[test]
    fn the_keys_change_only_an_entry_that_shows() {
        let mut state = State::new();
        state.listed(
            None,
            vec![entry(Kind::Dir, ".bulin"), entry(Kind::File, "a.wesl")],
        );
        assert!(state.update(Message::DeleteSelected).instruction.is_none());

        let _ = state.update(Message::Open(path("a.wesl")));
        assert!(matches!(
            state.update(Message::DeleteSelected).instruction,
            Some(Instruction::Delete(deleted)) if deleted == path("a.wesl")
        ));
        let _ = state.update(Message::RenameSelected);
        assert!(
            matches!(&state.editing, Some(Edit::Rename { from, .. }) if *from == path("a.wesl"))
        );
        let _ = state.update(Message::Cancel);

        state.changed(&Change::Removed(path("a.wesl")));
        assert!(state.update(Message::DeleteSelected).instruction.is_none());

        let _ = state.update(Message::Toggle(path(".bulin")));
        assert!(state.update(Message::DeleteSelected).instruction.is_none());
        let _ = state.update(Message::RenameSelected);
        assert!(state.editing.is_none(), "bulin's own directory stays");
    }

    #[test]
    fn the_arrow_keys_walk_the_shown_entries() {
        let mut state = State::new();
        state.listed(
            None,
            vec![entry(Kind::Dir, "sub"), entry(Kind::File, "z.wesl")],
        );
        let selected = |state: &State| state.selected.as_ref().map(ToString::to_string);

        let _ = state.update(Message::Next);
        assert_eq!(selected(&state).as_deref(), Some("sub"));
        assert!(matches!(
            state.update(Message::Enter).instruction,
            Some(Instruction::Expand(dir)) if dir == path("sub")
        ));
        let _ = state.update(Message::Enter);
        assert_eq!(
            selected(&state).as_deref(),
            Some("sub"),
            "its listing is on its way"
        );
        state.listed(Some(path("sub")), vec![entry(Kind::File, "sub/a.wesl")]);
        let _ = state.update(Message::Enter);
        assert_eq!(selected(&state).as_deref(), Some("sub/a.wesl"));
        assert!(matches!(
            state.update(Message::Activate).instruction,
            Some(Instruction::Keep(file)) if file == path("sub/a.wesl")
        ));

        let _ = state.update(Message::Next);
        let _ = state.update(Message::Next);
        assert_eq!(selected(&state).as_deref(), Some("z.wesl"), "it stops last");
        let _ = state.update(Message::Leave);
        assert_eq!(selected(&state).as_deref(), Some("z.wesl"));
        let _ = state.update(Message::Previous);
        assert_eq!(selected(&state).as_deref(), Some("sub/a.wesl"));

        let _ = state.update(Message::Leave);
        assert_eq!(selected(&state).as_deref(), Some("sub"));
        assert!(state.listings.contains_key(&Some(path("sub"))));
        let _ = state.update(Message::Leave);
        assert!(!state.listings.contains_key(&Some(path("sub"))));
        let _ = state.update(Message::Previous);
        assert_eq!(selected(&state).as_deref(), Some("sub"), "it stops first");
        let _ = state.update(Message::Last);
        assert_eq!(selected(&state).as_deref(), Some("z.wesl"));
        let _ = state.update(Message::First);
        assert_eq!(selected(&state).as_deref(), Some("sub"));
    }
}
