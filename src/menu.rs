//! The menu bar and its menus.

use iced::keyboard::{self, key};
use iced::widget::{button, column, mouse_area, rich_text, row, span, text};
use iced::{Element, Event, Fill, Subscription, Theme, event, mouse, window};

use crate::control::popover::popover;
use crate::control::{icon, item};
use crate::core;
use crate::core::settings::chord::{Key, Named};
use crate::core::settings::{Chord, Command};
use crate::documents;
use crate::recent::{self, Place};
use crate::settings::keymap;
use crate::theme;

/// How wide an open menu is.
const WIDTH: f32 = 300.0;

/// How wide the menu of recent folders and projects is, whose paths are long.
const RECENT_WIDTH: f32 = 420.0;

/// The menus of the bar, and the one that opens from another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Title {
    File,
    Edit,
    View,
    /// The recent folders and projects, next to the File menu.
    Recent,
}

#[derive(Debug, Clone)]
pub enum Message {
    /// Open this menu instead of the one that is open.
    Show(Title),
    Close,
    /// Close the submenu alone.
    Back,
    /// The mouse came over the entry of this menu with this index.
    Entered(Title, usize),
    MouseMoved,
    /// A key was pressed while the menus have the keys.
    Pressed(Chord),
    AltPressed,
    AltReleased,
    /// Something else was pressed while Alt was held.
    AltUsed,
    OpenFile,
    NewFile,
    SaveFile,
    SaveFileAs,
    OpenProject,
    NewProject,
    SaveProject,
    SaveProjectAs,
    OpenFolder,
    CloseFolder,
    OpenRecent(Place),
    ClearRecent,
    Undo,
    Redo,
    Find,
    Replace,
    ToggleExplorer,
    ShowActions,
    GoToFile,
    ToggleInlayHints,
    ToggleWhitespace,
    ToggleMinimap,
    /// Show the project's shader, whose tab may be closed.
    ShowMain,
    /// Make the document the user works on the main shader.
    SetMain,
    ShowPreview,
    ShowUniforms,
    CloseTab,
    NextTab,
    PreviousTab,
    MoveTabRight,
    MoveTabLeft,
    GoBack,
    GoForward,

    Settings,
}

/// What the menus are for.
#[derive(Debug, Clone, Copy)]
pub enum Work {
    Project,
    Folder { is_explorer_shown: bool },
}

/// What a menu offers.
pub struct Entry {
    label: Label,
    /// The command that does the same, if there is one.
    pub command: Option<Command>,
    /// The keys that do the same, or nothing.
    pub shortcut: String,
    /// Whether what it toggles is on.
    checked: bool,
    /// What it sends, unless it can't be used now.
    pub message: Option<Message>,
    /// Whether a line goes above it.
    starts_group: bool,
}

/// What an entry or a menu is called.
struct Label {
    text: String,
    /// Where the letter is that picks it.
    letter: Option<usize>,
}

impl Entry {
    fn is_enabled(&self) -> bool {
        self.message.is_some()
    }

    pub fn name(&self) -> &str {
        &self.label.text
    }

    #[cfg(test)]
    pub fn letter(&self) -> Option<char> {
        self.label.letter()
    }

    /// Whether it opens the menu `title`.
    fn opens(&self, title: Title) -> bool {
        matches!(self.message, Some(Message::Show(submenu)) if submenu == title)
    }
}

/// Which menu is open and where the keys are in it.
#[derive(Debug, Default)]
pub struct State {
    cursor: Option<Cursor>,
    /// Whether Alt is held and nothing else was pressed since.
    is_alt_alone: bool,
}

/// The place in the menus that the keys act on.
#[derive(Debug, Clone, Copy)]
struct Cursor {
    title: Title,
    /// Whether the menu shows, rather than the keys being on its title.
    is_open: bool,
    /// The index of the entry, counted over all groups.
    entry: Option<usize>,
    /// Whether the user got here by keys, which shows the letters to press.
    by_keys: bool,
    /// Whether the mouse has rested since the last key, so what a menu opens under it isn't picked.
    is_mouse_resting: bool,
}

impl Title {
    /// The menus of the bar, from left to right.
    pub const BAR: [Self; 3] = [Self::File, Self::Edit, Self::View];

    /// Its name, with `&` before the letter that opens it with Alt.
    fn label(self) -> &'static str {
        match self {
            Self::File => "&File",
            Self::Edit => "&Edit",
            Self::View => "&View",
            Self::Recent => "Open &Recent",
        }
    }

    /// The menu it opens from.
    fn parent(self) -> Option<Self> {
        match self {
            Self::File | Self::Edit | Self::View => None,
            Self::Recent => Some(Self::File),
        }
    }

    /// The chord that opens it.
    pub fn chord(self) -> Chord {
        let label = Label::new(self.label());
        let letter = label.letter().expect("invariant: every title has a letter");
        Chord {
            after: None,
            key: Key::Character(letter.to_string()),
            ctrl: false,
            shift: false,
            alt: true,
            logo: false,
        }
    }

    /// The menu of the bar that `chord` opens.
    pub fn opened_by(chord: &Chord) -> Option<Self> {
        Self::BAR.into_iter().find(|title| title.chord() == *chord)
    }
}

impl Label {
    /// The label `marked` with `&` before the letter that picks the entry.
    fn new(marked: &'static str) -> Self {
        Self {
            letter: marked.find('&'),
            text: marked.replacen('&', "", 1),
        }
    }

    /// The letter that picks the entry, lowercased.
    fn letter(&self) -> Option<char> {
        let letter = self.text[self.letter?..].chars().next()?;
        Some(letter.to_ascii_lowercase())
    }

    /// The label, with its letter underlined when `is_marked`.
    fn view<'a>(self, is_marked: bool) -> text::Rich<'a, (), Message> {
        let end = self.letter.map(|start| {
            let letter = self.text[start..].chars().next();
            start + letter.map_or(0, char::len_utf8)
        });
        let spans: Vec<text::Span<'a, ()>> = match (self.letter, end) {
            (Some(start), Some(end)) if is_marked => vec![
                span(self.text[..start].to_owned()),
                span(self.text[start..end].to_owned()).underline(true),
                span(self.text[end..].to_owned()),
            ],
            _ => vec![span(self.text)],
        };
        rich_text(spans)
            .wrapping(text::Wrapping::None)
            .ellipsis(text::Ellipsis::Middle)
    }
}

impl State {
    /// Whether a menu is open or the keys are on the bar.
    pub fn is_active(&self) -> bool {
        self.cursor.is_some()
    }

    /// Takes in that a key other than Alt was pressed.
    pub fn key_pressed(&mut self) {
        self.is_alt_alone = false;
    }

    /// Opens `title` for the keys, on its first entry.
    pub fn open(&mut self, title: Title, entries: impl Fn(Title) -> Vec<Entry>) {
        self.is_alt_alone = false;
        self.cursor = Some(Cursor {
            title,
            is_open: true,
            entry: entries(title).iter().position(Entry::is_enabled),
            by_keys: true,
            is_mouse_resting: true,
        });
    }

    /// Puts the keys on the bar.
    pub fn focus(&mut self) {
        self.is_alt_alone = false;
        self.cursor = Some(Cursor {
            title: Title::File,
            is_open: false,
            entry: None,
            by_keys: true,
            is_mouse_resting: true,
        });
    }

    /// Moves through the menus, whose entries `entries` tells. Returns what the user picked, which
    /// closes them, or `Close` when they gave up.
    pub fn update(
        &mut self,
        message: Message,
        entries: impl Fn(Title) -> Vec<Entry>,
    ) -> Option<Message> {
        match message {
            Message::AltPressed => {
                self.is_alt_alone = true;
                None
            }
            Message::AltUsed => {
                self.is_alt_alone = false;
                None
            }
            Message::AltReleased => {
                if !std::mem::take(&mut self.is_alt_alone) {
                    None
                } else if self.cursor.take().is_some() {
                    Some(Message::Close)
                } else {
                    self.focus();
                    None
                }
            }
            Message::MouseMoved => {
                if let Some(cursor) = &mut self.cursor {
                    cursor.is_mouse_resting = false;
                }
                None
            }
            Message::Show(title) => {
                self.cursor = Some(Cursor {
                    title,
                    is_open: true,
                    entry: None,
                    by_keys: false,
                    is_mouse_resting: false,
                });
                None
            }
            Message::Entered(title, index) => {
                let cursor = self.cursor.as_mut()?;
                if cursor.is_mouse_resting {
                    return None;
                }
                (cursor.title, cursor.entry) = (title, Some(index));
                // The mouse opens a submenu without a click.
                if let Some(Message::Show(submenu)) = entries(title).get(index)?.message {
                    (cursor.title, cursor.entry) = (submenu, None);
                }
                None
            }
            Message::Back => {
                self.leave(&entries);
                None
            }
            Message::Pressed(chord) => self.pressed(chord, entries),
            picked => {
                self.cursor = None;
                Some(picked)
            }
        }
    }

    fn pressed(&mut self, chord: Chord, entries: impl Fn(Title) -> Vec<Entry>) -> Option<Message> {
        self.is_alt_alone = false;
        let cursor = self.cursor.as_mut()?;
        cursor.by_keys = true;
        cursor.is_mouse_resting = true;
        if chord.ctrl || chord.logo {
            return None;
        }

        let bar = cursor.title.parent().unwrap_or(cursor.title);
        let column = Title::BAR.iter().position(|title| *title == bar)?;
        let list = entries(cursor.title);
        let enabled: Vec<_> = (0..list.len())
            .filter(|index| list[*index].is_enabled())
            .collect();
        let at = |entry| enabled.iter().position(|index| Some(*index) == entry);

        let picked = match &chord.key {
            Key::Character(letter) => {
                let letter = letter.chars().next();
                if chord.alt || !cursor.is_open {
                    let mut titles = Title::BAR.into_iter();
                    if let Some(title) =
                        titles.find(|title| Label::new(title.label()).letter() == letter)
                    {
                        self.open(title, entries);
                        return None;
                    }
                }
                if !cursor.is_open {
                    return None;
                }
                enabled
                    .into_iter()
                    .find(|index| list[*index].label.letter() == letter)?
            }
            Key::Named(_) if chord.alt || chord.shift => return None,
            Key::Named(Named::ArrowLeft) if cursor.title.parent().is_some() => {
                self.leave(&entries);
                return None;
            }
            Key::Named(named @ (Named::ArrowLeft | Named::ArrowRight)) => {
                let is_right = *named == Named::ArrowRight;
                if is_right
                    && let Some(entry) = cursor.entry
                    && let Some(Message::Show(submenu)) = list.get(entry)?.message
                {
                    self.open(submenu, entries);
                    return None;
                }
                let by = if is_right { 1 } else { Title::BAR.len() - 1 };
                let title = Title::BAR[(column + by) % Title::BAR.len()];
                if cursor.is_open {
                    self.open(title, entries);
                } else {
                    cursor.title = title;
                }
                return None;
            }
            Key::Named(Named::ArrowDown | Named::ArrowUp | Named::Enter | Named::Space)
                if !cursor.is_open =>
            {
                let title = cursor.title;
                self.open(title, entries);
                return None;
            }
            Key::Named(Named::ArrowDown) => {
                let next = at(cursor.entry).map_or(0, |at| (at + 1) % enabled.len());
                cursor.entry = enabled.get(next).copied();
                return None;
            }
            Key::Named(Named::ArrowUp) => {
                let last = enabled.len().saturating_sub(1);
                let previous = at(cursor.entry).and_then(|at| at.checked_sub(1));
                cursor.entry = enabled.get(previous.unwrap_or(last)).copied();
                return None;
            }
            Key::Named(Named::Home) => {
                cursor.entry = enabled.first().copied();
                return None;
            }
            Key::Named(Named::End) => {
                cursor.entry = enabled.last().copied();
                return None;
            }
            Key::Named(Named::Enter | Named::Space) => cursor.entry?,
            // An open menu closes itself.
            Key::Named(Named::Escape) => {
                self.cursor = None;
                return Some(Message::Close);
            }
            Key::Named(_) => return None,
        };
        match list.into_iter().nth(picked)?.message? {
            Message::Show(submenu) => {
                self.open(submenu, entries);
                None
            }
            message => {
                self.cursor = None;
                Some(message)
            }
        }
    }

    /// Goes from a submenu back to the entry that opened it.
    fn leave(&mut self, entries: &impl Fn(Title) -> Vec<Entry>) {
        if let Some(cursor) = &mut self.cursor
            && let Some(parent) = cursor.title.parent()
        {
            let submenu = cursor.title;
            cursor.entry = entries(parent)
                .iter()
                .position(|entry| entry.opens(submenu));
            cursor.title = parent;
        }
    }

    /// The keys the menus take, and what tells a press of Alt on its own.
    pub fn subscription(&self) -> Subscription<Message> {
        let mut subscriptions = Vec::new();
        // On a Mac, Alt types characters and the menus have no such key.
        if cfg!(not(target_os = "macos")) {
            subscriptions.push(event::listen_with(|event, _status, _window| match event {
                Event::Keyboard(keyboard::Event::KeyPressed {
                    key: keyboard::Key::Named(key::Named::Alt),
                    modifiers,
                    repeat: false,
                    ..
                }) if (modifiers - keyboard::Modifiers::ALT).is_empty() => {
                    Some(Message::AltPressed)
                }
                Event::Keyboard(keyboard::Event::KeyReleased {
                    key: keyboard::Key::Named(key::Named::Alt),
                    ..
                }) => Some(Message::AltReleased),
                _ => None,
            }));
        }
        if self.is_alt_alone {
            subscriptions.push(event::listen_with(|event, _status, _window| match event {
                Event::Keyboard(keyboard::Event::KeyPressed {
                    key: keyboard::Key::Named(key::Named::Alt),
                    ..
                }) => None,
                Event::Keyboard(keyboard::Event::KeyPressed { .. })
                | Event::Mouse(
                    mouse::Event::ButtonPressed(_) | mouse::Event::WheelScrolled { .. },
                )
                | Event::Window(window::Event::Unfocused) => Some(Message::AltUsed),
                _ => None,
            }));
        }
        let Some(cursor) = self.cursor else {
            return Subscription::batch(subscriptions);
        };
        subscriptions.push(keyboard::listen().filter_map(|event| {
            let keyboard::Event::KeyPressed {
                key,
                physical_key,
                modifiers,
                repeat,
                ..
            } = event
            else {
                return None;
            };
            let chord = keymap::chord(&key, physical_key, modifiers)?;
            // Held down, only the arrows go on.
            let is_arrow = matches!(
                chord.key,
                Key::Named(
                    Named::ArrowUp | Named::ArrowDown | Named::ArrowLeft | Named::ArrowRight
                )
            );
            (is_arrow || !repeat).then_some(Message::Pressed(chord))
        }));
        if !cursor.is_open {
            // An open menu closes itself.
            subscriptions.push(event::listen_with(|event, _status, _window| {
                matches!(event, Event::Mouse(mouse::Event::ButtonPressed(_)))
                    .then_some(Message::Close)
            }));
        }
        if cursor.is_mouse_resting {
            subscriptions.push(event::listen_with(|event, _status, _window| {
                matches!(event, Event::Mouse(mouse::Event::CursorMoved { .. }))
                    .then_some(Message::MouseMoved)
            }));
        }
        Subscription::batch(subscriptions)
    }

    /// The menu bar, with the open menu below its title. Its titles do nothing unless `enabled`.
    pub fn view<'a>(
        &self,
        enabled: bool,
        entries: impl Fn(Title) -> Vec<Entry>,
    ) -> Element<'a, Message> {
        let cursor = self.cursor;
        let open = cursor.filter(|cursor| cursor.is_open);
        let is_marked = self.is_alt_alone || cursor.is_some_and(|cursor| cursor.by_keys);
        row(Title::BAR.into_iter().map(|title| {
            let is_here =
                |cursor: Cursor| cursor.title == title || cursor.title.parent() == Some(title);
            let is_current = cursor.is_some_and(is_here);
            let anchor = button(Label::new(title.label()).view(is_marked && enabled))
                .padding([3, 8])
                .style(move |theme: &Theme, status| {
                    let status = if is_current {
                        button::Status::Hovered
                    } else {
                        status
                    };
                    theme::flat(theme, status)
                })
                .on_press_maybe(enabled.then_some(Message::Show(title)));
            // While a menu is open, moving along the bar opens the others.
            let anchor: Element<'a, Message> = if open.is_some() && !is_current {
                mouse_area(anchor).on_enter(Message::Show(title)).into()
            } else {
                mouse_area(anchor).into()
            };
            let menu = open.filter(|cursor| is_here(*cursor)).map(|cursor| {
                panel(title, entries(title), WIDTH, cursor, |entry| {
                    let submenu = match entry.message {
                        Some(Message::Show(submenu)) => submenu,
                        _ => return None,
                    };
                    let panel = (cursor.title == submenu)
                        .then(|| panel(submenu, entries(submenu), RECENT_WIDTH, cursor, |_| None));
                    Some(panel)
                })
            });
            popover(anchor, menu, Message::Close).into()
        }))
        .into()
    }
}

/// The menu `title` with a line between its groups, `width` wide. `submenu` tells whether an entry
/// opens another menu, and that menu while it is open.
fn panel<'a>(
    title: Title,
    entries: Vec<Entry>,
    width: f32,
    cursor: Cursor,
    submenu: impl Fn(&Entry) -> Option<Option<Element<'a, Message>>>,
) -> Element<'a, Message> {
    let mut rows = Vec::new();
    for (index, entry) in entries.into_iter().enumerate() {
        if entry.starts_group && index > 0 {
            rows.push(item::separator());
        }
        let submenu = submenu(&entry);
        let is_selected = if cursor.title == title {
            cursor.entry == Some(index)
        } else {
            entry.opens(cursor.title)
        };
        let label = entry.label.view(cursor.by_keys).width(Fill);
        let mark = entry.checked.then_some(icon::CHECK);
        let row = item::selectable(
            mark,
            label.into(),
            entry.shortcut,
            entry.message,
            Some(is_selected),
        );
        let row = mouse_area(row).on_enter(Message::Entered(title, index));
        rows.push(match submenu {
            Some(panel) => popover(row, panel, Message::Back).submenu().into(),
            None => row.into(),
        });
    }
    column(rows).width(width).padding(4).into()
}

/// What `command` does as an entry of the menus, unless they don't offer it now.
pub fn find(command: Command, entries: impl Fn(Title) -> Vec<Entry>) -> Option<Message> {
    Title::BAR
        .into_iter()
        .flat_map(entries)
        .find(|entry| entry.command == Some(command))?
        .message
}

/// The entries of the menu `title`: a project's files and the project itself, or a
/// folder's. Find and Replace can be used only while the find bar is available, and going back and
/// forward only while there is a place to go to. The main shader can be shown only when
/// `can_show_main`, and the document in front become it only when `can_set_main`. The recent folders come before the recent projects.
pub fn entries(
    title: Title,
    work: Work,
    can_show_main: bool,
    can_set_main: bool,
    documents: &documents::State,
    recent: &recent::State,
    settings: &core::Settings,
) -> Vec<Entry> {
    let entry = |label: &'static str, shortcut: &str, message| Entry {
        label: Label::new(label),
        command: None,
        shortcut: shortcut.to_owned(),
        checked: false,
        message: Some(message),
        starts_group: false,
    };
    let command = |label: &'static str, command, message| Entry {
        label: Label::new(label),
        command: Some(command),
        shortcut: settings
            .keybindings
            .chords(command)
            .first()
            .map(core::settings::Chord::label)
            .unwrap_or_default(),
        checked: false,
        message: Some(message),
        starts_group: false,
    };

    let open_recent = command(Title::Recent.label(), Command::OpenRecent, Message::Close);
    let open_recent = Entry {
        message: (!recent.places().is_empty()).then_some(Message::Show(Title::Recent)),
        shortcut: format!("{}  ›", open_recent.shortcut),
        ..open_recent
    };

    let groups = match title {
        Title::File => match work {
            Work::Project => vec![
                vec![
                    command("&New File", Command::NewFile, Message::NewFile),
                    command("&Open File…", Command::OpenFile, Message::OpenFile),
                    entry("&Save File", "Ctrl+S", Message::SaveFile),
                    command("Save File &As…", Command::SaveFileAs, Message::SaveFileAs),
                    command("&Close Tab", Command::CloseTab, Message::CloseTab),
                ],
                vec![
                    command("New &Project", Command::NewProject, Message::NewProject),
                    command("Open Projec&t…", Command::OpenProject, Message::OpenProject),
                    command("Sa&ve Project", Command::SaveProject, Message::SaveProject),
                    command(
                        "Save Pro&ject As…",
                        Command::SaveProjectAs,
                        Message::SaveProjectAs,
                    ),
                ],
                vec![
                    command("Open &Folder…", Command::OpenFolder, Message::OpenFolder),
                    open_recent,
                ],
            ],
            Work::Folder { .. } => vec![
                vec![
                    entry("&Save", "Ctrl+S", Message::SaveFile),
                    command("&Close Tab", Command::CloseTab, Message::CloseTab),
                ],
                vec![
                    command("Open &Folder…", Command::OpenFolder, Message::OpenFolder),
                    command("Open Projec&t…", Command::OpenProject, Message::OpenProject),
                    open_recent,
                    command("C&lose Folder", Command::CloseFolder, Message::CloseFolder),
                ],
            ],
        },
        Title::Recent => {
            let open = |place: &Place| Entry {
                label: Label {
                    text: place.label(),
                    letter: None,
                },
                ..entry("", "", Message::OpenRecent(place.clone()))
            };
            let (folders, projects): (Vec<_>, Vec<_>) = recent
                .places()
                .iter()
                .partition(|place| matches!(place, Place::Folder(_)));
            [folders, projects]
                .into_iter()
                .filter(|places| !places.is_empty())
                .map(|places| places.into_iter().map(open).collect())
                .chain([vec![entry(
                    "&Clear Recently Opened",
                    "",
                    Message::ClearRecent,
                )]])
                .collect()
        }
        Title::Edit => {
            let find = |label, shortcut, message| Entry {
                message: settings.editor.find.then_some(message),
                ..entry(label, shortcut, Message::Close)
            };
            vec![
                vec![
                    command("&Undo", Command::Undo, Message::Undo),
                    command("&Redo", Command::Redo, Message::Redo),
                ],
                vec![
                    find("&Find", "Ctrl+F", Message::Find),
                    find("R&eplace", "Ctrl+H", Message::Replace),
                ],
            ]
        }
        Title::View => vec![
            vec![
                command("All A&ctions…", Command::ShowActions, Message::ShowActions),
                command("&Go to File…", Command::GoToFile, Message::GoToFile),
            ],
            vec![Entry {
                checked: matches!(
                    work,
                    Work::Folder {
                        is_explorer_shown: true
                    }
                ),
                message: matches!(work, Work::Folder { .. }).then_some(Message::ToggleExplorer),
                ..command(
                    "&Explorer",
                    Command::ToggleExplorer,
                    Message::ToggleExplorer,
                )
            }],
            vec![
                Entry {
                    message: can_show_main.then_some(Message::ShowMain),
                    ..command("&Main Shader", Command::ShowMain, Message::ShowMain)
                },
                Entry {
                    message: can_set_main.then_some(Message::SetMain),
                    ..command(
                        "Set Tab &as Main Shader",
                        Command::SetMain,
                        Message::SetMain,
                    )
                },
                command("&Preview", Command::ShowPreview, Message::ShowPreview),
                command("&Uniforms", Command::ShowUniforms, Message::ShowUniforms),
            ],
            vec![
                Entry {
                    message: documents.leads(-1).then_some(Message::GoBack),
                    ..command("Go &Back", Command::GoBack, Message::GoBack)
                },
                Entry {
                    message: documents.leads(1).then_some(Message::GoForward),
                    ..command("Go &Forward", Command::GoForward, Message::GoForward)
                },
            ],
            vec![
                command("Ne&xt Tab", Command::NextTab, Message::NextTab),
                command("P&revious Tab", Command::PreviousTab, Message::PreviousTab),
                command(
                    "Move &Tab to Next Pane",
                    Command::MoveTabRight,
                    Message::MoveTabRight,
                ),
                command(
                    "Move Tab t&o Previous Pane",
                    Command::MoveTabLeft,
                    Message::MoveTabLeft,
                ),
            ],
            vec![
                Entry {
                    checked: settings.editor.inlay_hints,
                    ..command(
                        "&Inlay Hints",
                        Command::ToggleInlayHints,
                        Message::ToggleInlayHints,
                    )
                },
                Entry {
                    checked: settings.editor.render_whitespace,
                    ..command(
                        "&Whitespace",
                        Command::ToggleWhitespace,
                        Message::ToggleWhitespace,
                    )
                },
                Entry {
                    checked: settings.editor.minimap,
                    ..command("Mi&nimap", Command::ToggleMinimap, Message::ToggleMinimap)
                },
            ],
            vec![command(
                "&Settings…",
                Command::OpenSettings,
                Message::Settings,
            )],
        ],
    };
    groups
        .into_iter()
        .flat_map(|group: Vec<Entry>| {
            let entries = group.into_iter().enumerate();
            entries.map(|(index, entry)| Entry {
                starts_group: index == 0,
                ..entry
            })
        })
        .collect()
}
