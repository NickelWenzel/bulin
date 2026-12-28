//! The menu bar and its menus.

use std::borrow::Cow;

use iced::widget::{button, column, mouse_area, row, text};
use iced::{Element, Theme};

use crate::application::Mode;
use crate::control::popover::popover;
use crate::control::{icon, item};
use crate::core;
use crate::core::settings::Command;
use crate::documents;
use crate::recent::{self, Place};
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
    ToggleInlayHints,
    ToggleWhitespace,
    /// Show the project's shader, whose tab may be closed.
    ShowMain,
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

/// What a menu offers.
pub struct Entry {
    label: Cow<'static, str>,
    /// The keys that do the same, or nothing.
    shortcut: String,
    /// Whether what it toggles is on.
    checked: bool,
    /// What it sends, unless it can't be used now.
    pub message: Option<Message>,
}

/// The menu bar, with the menu `open` below its title. Its titles do nothing unless `enabled`.
pub fn view<'a>(
    open: Option<Title>,
    enabled: bool,
    mode: &Mode,
    documents: &documents::State,
    recent: &recent::State,
    settings: &core::Settings,
) -> Element<'a, Message> {
    let titles = [
        (Title::File, "File"),
        (Title::Edit, "Edit"),
        (Title::View, "View"),
    ];
    row(titles.into_iter().map(|(title, label)| {
        let is_open = open == Some(title) || (open == Some(Title::Recent) && title == Title::File);
        let anchor = button(text(label))
            .padding([3, 8])
            .style(move |theme: &Theme, status| {
                let status = if is_open {
                    button::Status::Hovered
                } else {
                    status
                };
                theme::flat(theme, status)
            })
            .on_press_maybe(enabled.then_some(Message::Show(title)));
        // While a menu is open, moving along the bar opens the others.
        let anchor: Element<'a, Message> = if open.is_some() && !is_open {
            mouse_area(anchor).on_enter(Message::Show(title)).into()
        } else {
            mouse_area(anchor).into()
        };
        let menu = is_open.then(|| {
            let groups = entries(title, mode, documents, recent, settings);
            panel(groups, WIDTH, |entry| {
                let submenu = match entry.message {
                    Some(Message::Show(submenu)) => Some(submenu),
                    _ => None,
                };
                let entry = mouse_area(view_entry(entry));
                let Some(submenu) = submenu else {
                    // Moving to another entry closes the submenu.
                    return if open == Some(title) {
                        entry.into()
                    } else {
                        entry.on_enter(Message::Show(title)).into()
                    };
                };
                let entries = (open == Some(submenu)).then(|| {
                    let groups = entries(submenu, mode, documents, recent, settings);
                    panel(groups, RECENT_WIDTH, view_entry)
                });
                let entry = entry.on_enter(Message::Show(submenu));
                popover(entry, entries, Message::Show(title))
                    .submenu()
                    .into()
            })
        });
        popover(anchor, menu, Message::Close).into()
    }))
    .into()
}

/// A menu of `groups` with a line between them, `width` wide, showing each entry as `view` does.
fn panel<'a>(
    groups: Vec<Vec<Entry>>,
    width: f32,
    view: impl Fn(Entry) -> Element<'a, Message>,
) -> Element<'a, Message> {
    let mut rows = Vec::new();
    for group in groups {
        if !rows.is_empty() {
            rows.push(item::separator());
        }
        rows.extend(group.into_iter().map(&view));
    }
    column(rows).width(width).padding(4).into()
}

fn view_entry<'a>(entry: Entry) -> Element<'a, Message> {
    let mark = entry.checked.then_some(icon::CHECK);
    item::item(mark, entry.label, entry.shortcut, entry.message)
}

/// The groups of entries in the menu `title`: a project's files and the project itself, or a
/// folder's. Find and Replace can be used only while the find bar is available, and going back and
/// forward only while there is a place to go to. The recent folders come before the recent projects.
pub fn entries(
    title: Title,
    mode: &Mode,
    documents: &documents::State,
    recent: &recent::State,
    settings: &core::Settings,
) -> Vec<Vec<Entry>> {
    let entry = |label: &'static str, shortcut: &str, message| Entry {
        label: label.into(),
        shortcut: shortcut.to_owned(),
        checked: false,
        message: Some(message),
    };
    let command = |label: &'static str, command, message| Entry {
        label: label.into(),
        shortcut: settings
            .keybindings
            .chords(command)
            .first()
            .map(core::settings::Chord::label)
            .unwrap_or_default(),
        checked: false,
        message: Some(message),
    };

    let open_recent = Entry {
        message: (!recent.places().is_empty()).then_some(Message::Show(Title::Recent)),
        ..entry("Open Recent", "›", Message::Close)
    };

    match title {
        Title::File => match mode {
            Mode::Project(_) => vec![
                vec![
                    entry("New File", "", Message::NewFile),
                    entry("Open File…", "", Message::OpenFile),
                    entry("Save File", "Ctrl+S", Message::SaveFile),
                    entry("Save File As…", "", Message::SaveFileAs),
                    command("Close Tab", Command::CloseTab, Message::CloseTab),
                ],
                vec![
                    entry("New Project", "", Message::NewProject),
                    entry("Open Project…", "", Message::OpenProject),
                    entry("Save Project", "", Message::SaveProject),
                    entry("Save Project As…", "", Message::SaveProjectAs),
                ],
                vec![entry("Open Folder…", "", Message::OpenFolder), open_recent],
            ],
            Mode::Folder(_) => vec![
                vec![
                    entry("Save", "Ctrl+S", Message::SaveFile),
                    command("Close Tab", Command::CloseTab, Message::CloseTab),
                ],
                vec![
                    entry("Open Folder…", "", Message::OpenFolder),
                    entry("Open Project…", "", Message::OpenProject),
                    open_recent,
                    entry("Close Folder", "", Message::CloseFolder),
                ],
            ],
        },
        Title::Recent => {
            let open = |place: &Place| Entry {
                label: place.label().into(),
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
                    "Clear Recently Opened",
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
                    command("Undo", Command::Undo, Message::Undo),
                    command("Redo", Command::Redo, Message::Redo),
                ],
                vec![
                    find("Find", "Ctrl+F", Message::Find),
                    find("Replace", "Ctrl+H", Message::Replace),
                ],
            ]
        }
        Title::View => vec![
            match mode {
                Mode::Project(_) => vec![entry("Main Shader", "", Message::ShowMain)],
                Mode::Folder(_) => Vec::new(),
            }
            .into_iter()
            .chain([
                command("Preview", Command::ShowPreview, Message::ShowPreview),
                command("Uniforms", Command::ShowUniforms, Message::ShowUniforms),
            ])
            .collect(),
            vec![
                Entry {
                    message: documents.leads(-1).then_some(Message::GoBack),
                    ..command("Go Back", Command::GoBack, Message::GoBack)
                },
                Entry {
                    message: documents.leads(1).then_some(Message::GoForward),
                    ..command("Go Forward", Command::GoForward, Message::GoForward)
                },
            ],
            vec![
                command("Next Tab", Command::NextTab, Message::NextTab),
                command("Previous Tab", Command::PreviousTab, Message::PreviousTab),
                command(
                    "Move Tab to Next Pane",
                    Command::MoveTabRight,
                    Message::MoveTabRight,
                ),
                command(
                    "Move Tab to Previous Pane",
                    Command::MoveTabLeft,
                    Message::MoveTabLeft,
                ),
            ],
            vec![
                Entry {
                    checked: settings.editor.inlay_hints,
                    ..command(
                        "Inlay Hints",
                        Command::ToggleInlayHints,
                        Message::ToggleInlayHints,
                    )
                },
                Entry {
                    checked: settings.editor.render_whitespace,
                    ..command(
                        "Whitespace",
                        Command::ToggleWhitespace,
                        Message::ToggleWhitespace,
                    )
                },
            ],
            vec![entry("Settings…", "", Message::Settings)],
        ],
    }
}
