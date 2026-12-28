//! The menu bar and its menus.

use iced::widget::{button, column, mouse_area, row, text};
use iced::{Element, Theme};

use crate::application::Mode;
use crate::control::popover::popover;
use crate::control::{icon, item};
use crate::core;
use crate::core::settings::Command;
use crate::documents;
use crate::theme;

/// How wide an open menu is.
const WIDTH: f32 = 260.0;

/// The menus of the bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Title {
    File,
    Edit,
    View,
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
    label: &'static str,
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
    settings: &core::Settings,
) -> Element<'a, Message> {
    let titles = [
        (Title::File, "File"),
        (Title::Edit, "Edit"),
        (Title::View, "View"),
    ];
    row(titles.into_iter().map(|(title, label)| {
        let is_open = open == Some(title);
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
            let mut rows = Vec::new();
            for group in entries(title, mode, documents, settings) {
                if !rows.is_empty() {
                    rows.push(item::separator());
                }
                rows.extend(group.into_iter().map(|entry| {
                    let mark = entry.checked.then_some(icon::CHECK);
                    item::item(mark, entry.label, entry.shortcut, entry.message)
                }));
            }
            column(rows).width(WIDTH).padding(4)
        });
        popover(anchor, menu, Message::Close).into()
    }))
    .into()
}

/// The groups of entries in the menu `title`: a project's files and the project itself, or a
/// folder's. Find and Replace can be used only while the find bar is available, and going back and
/// forward only while there is a place to go to.
pub fn entries(
    title: Title,
    mode: &Mode,
    documents: &documents::State,
    settings: &core::Settings,
) -> Vec<Vec<Entry>> {
    let entry = |label, shortcut: &str, message| Entry {
        label,
        shortcut: shortcut.to_owned(),
        checked: false,
        message: Some(message),
    };
    let command = |label, command, message| Entry {
        label,
        shortcut: settings
            .keybindings
            .chords(command)
            .first()
            .map(core::settings::Chord::label)
            .unwrap_or_default(),
        checked: false,
        message: Some(message),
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
                vec![entry("Open Folder…", "", Message::OpenFolder)],
            ],
            Mode::Folder(_) => vec![
                vec![
                    entry("Save", "Ctrl+S", Message::SaveFile),
                    command("Close Tab", Command::CloseTab, Message::CloseTab),
                ],
                vec![
                    entry("Open Folder…", "", Message::OpenFolder),
                    entry("Open Project…", "", Message::OpenProject),
                    entry("Close Folder", "", Message::CloseFolder),
                ],
            ],
        },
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
