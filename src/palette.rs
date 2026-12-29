//! The panel that finds files and actions by their name.

use std::cmp::Reverse;

use iced::keyboard::{self, key};
use iced::widget::{self, column, container, mouse_area, operation, rich_text, row, scrollable};
use iced::widget::{span, text, text_input};
use iced::{Center, Element, Event, Fill, Shrink, Subscription, Task, event, mouse};

use crate::action::Action;
use crate::control::item;
use crate::control::reveal::reveal;
use crate::control::typing::typing;
use crate::core::folder::{Kind, Path};
use crate::core::fuzzy;
use crate::core::settings::Command;
use crate::{documents, menu, theme};

/// What the text starts with that looks for an action rather than a file.
const ACTIONS: char = '>';

/// How high the list gets before it scrolls.
const HEIGHT: f32 = 390.0;

const ROW_HEIGHT: f32 = 26.0;

/// How many entries PageUp and PageDown skip.
const PAGE: usize = 14;

/// How many entries show at most. Nobody reads on that far, and drawing them all would take long.
const MOST: usize = 200;

/// What a match in the name of a file counts more than one in its directory.
const IN_NAME: i32 = 1000;

const INPUT: &str = "palette-input";
const ROWS: &str = "palette-rows";

/// What the panel looks for when it opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Search {
    Actions,
    Files,
}

/// Something to pick.
#[derive(Debug, Clone)]
pub struct Entry {
    pub glyph: Option<char>,
    pub label: String,
    /// What stands back behind the label: the directory of a file.
    pub detail: String,
    pub shortcut: String,
    pub pick: Pick,
}

/// What an entry does.
#[derive(Debug, Clone)]
pub enum Pick {
    Command(Command),
    Menu(menu::Message),
    /// Start naming a new file or directory in the explorer.
    Create(Kind),
    /// Pause or start the clock.
    ToggleTime,
    ResetTime,
    AddTime,
    /// Turn to this open document.
    Document(documents::Id),
    /// Open this file of the folder.
    File(Path),
}

pub struct State {
    actions: Vec<Entry>,
    files: Vec<Entry>,
    /// What the user typed.
    typed: String,
    /// The entries that match, the best first.
    found: Vec<Found>,
    /// How many match besides those.
    more: usize,
    /// Which of the found entries Enter picks.
    selected: usize,
    /// Whether the mouse has rested since the list last changed, so what comes to lie under it isn't
    /// selected.
    is_mouse_resting: bool,
}

/// An entry that matches.
struct Found {
    /// The entry's index in its list.
    entry: usize,
    /// The matched characters of the label.
    label: Vec<usize>,
    /// The matched characters of the detail.
    detail: Vec<usize>,
}

#[derive(Debug, Clone)]
pub enum Message {
    Typed(String),
    Previous,
    Next,
    PageUp,
    PageDown,
    MouseMoved,
    /// The mouse is over the found entry with this index.
    Pointed(usize),
    /// The user clicked the found entry with this index.
    Picked(usize),
    Submitted,
}

pub enum Instruction {
    /// Do what this entry does.
    Pick(Entry),
}

impl State {
    /// The panel looking for `search`, and the task that gives it the keys.
    pub fn new(search: Search, actions: Vec<Entry>, files: Vec<Entry>) -> (Self, Task<Message>) {
        let mut state = Self {
            actions,
            files,
            typed: String::new(),
            found: Vec::new(),
            more: 0,
            selected: 0,
            is_mouse_resting: true,
        };
        let task = state.search(search);
        (state, task)
    }

    /// Looks for `search` from the start. When it does that already, selects the next entry.
    pub fn search(&mut self, search: Search) -> Task<Message> {
        let was_open = !self.found.is_empty();
        if was_open && self.searched() == search {
            return self.select((self.selected + 1) % self.found.len());
        }
        self.typed = match search {
            Search::Actions => ACTIONS.to_string(),
            Search::Files => String::new(),
        };
        self.find();
        let input = widget::Id::new(INPUT);
        Task::batch([
            operation::focus(input.clone()).chain(operation::move_cursor_to_end(input)),
            self.select(0),
        ])
    }

    /// Takes in the `files` there are now, keeping the selected one.
    pub fn list(&mut self, files: Vec<Entry>) -> Task<Message> {
        if self.searched() == Search::Actions {
            self.files = files;
            return Task::none();
        }
        let name = |entry: &Entry| (entry.label.clone(), entry.detail.clone());
        let selected = self.entry(self.selected).map(name);
        self.files = files;
        self.find();
        let index = (0..self.found.len()).find(|index| self.entry(*index).map(name) == selected);
        self.select(index.unwrap_or(0))
    }

    pub fn update(&mut self, message: Message) -> Action<Instruction, Message> {
        let last = self.found.len().saturating_sub(1);
        match message {
            Message::Typed(typed) => {
                self.typed = typed;
                self.find();
                Action::task(self.select(0))
            }
            Message::Previous => {
                Action::task(self.select(self.selected.checked_sub(1).unwrap_or(last)))
            }
            Message::Next if self.selected < last => Action::task(self.select(self.selected + 1)),
            Message::Next => Action::task(self.select(0)),
            Message::PageUp => Action::task(self.select(self.selected.saturating_sub(PAGE))),
            Message::PageDown => Action::task(self.select((self.selected + PAGE).min(last))),
            Message::MouseMoved => {
                self.is_mouse_resting = false;
                Action::none()
            }
            Message::Pointed(index) => {
                if !self.is_mouse_resting {
                    // It shows already, so nothing scrolls away under the mouse.
                    self.selected = index;
                }
                Action::none()
            }
            Message::Picked(index) => self.pick(index),
            Message::Submitted => self.pick(self.selected),
        }
    }

    fn pick(&self, index: usize) -> Action<Instruction, Message> {
        match self.entry(index) {
            Some(entry) => Action::instruction(Instruction::Pick(entry.clone())),
            None => Action::none(),
        }
    }

    /// Selects the found entry `index` and scrolls to it.
    fn select(&mut self, index: usize) -> Task<Message> {
        self.selected = index;
        self.is_mouse_resting = true;
        iced::advanced::widget::operate(reveal(
            widget::Id::new(ROWS),
            index as f32 * ROW_HEIGHT,
            ROW_HEIGHT,
        ))
    }

    /// What the text looks for.
    fn searched(&self) -> Search {
        if self.typed.starts_with(ACTIONS) {
            Search::Actions
        } else {
            Search::Files
        }
    }

    fn entries(&self) -> &[Entry] {
        match self.searched() {
            Search::Actions => &self.actions,
            Search::Files => &self.files,
        }
    }

    /// The found entry `index`.
    fn entry(&self, index: usize) -> Option<&Entry> {
        self.entries().get(self.found.get(index)?.entry)
    }

    /// Finds the entries that match the text.
    fn find(&mut self) {
        let query = self.typed.trim_start_matches(ACTIONS).trim();
        let mut found: Vec<_> = self
            .entries()
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                if let Some(found) = fuzzy::find(query, &entry.label) {
                    let score = found.score + IN_NAME;
                    let found = Found {
                        entry: index,
                        label: found.places,
                        detail: Vec::new(),
                    };
                    return Some((score, entry.label.len(), found));
                }
                if entry.detail.is_empty() {
                    return None;
                }
                let path = format!("{}/{}", entry.detail, entry.label);
                let matched = fuzzy::find(query, &path)?;
                let start = entry.detail.chars().count() + 1;
                let (detail, label): (Vec<_>, Vec<_>) =
                    matched.places.into_iter().partition(|place| *place < start);
                let found = Found {
                    entry: index,
                    label: label.into_iter().map(|place| place - start).collect(),
                    detail,
                };
                Some((matched.score, path.len(), found))
            })
            .collect();
        // Without a text, they stay in the order they came in, as do actions that match equally well.
        if !query.is_empty() {
            let is_file = self.searched() == Search::Files;
            found.sort_by_key(|(score, length, _)| {
                (Reverse(*score), if is_file { *length } else { 0 })
            });
        }
        self.more = found.len().saturating_sub(MOST);
        self.found = found
            .into_iter()
            .take(MOST)
            .map(|(_, _, found)| found)
            .collect();
    }

    /// The keys that walk the list, which the input has no use for, and what tells that the mouse
    /// moves.
    pub fn subscription(&self) -> Subscription<Message> {
        let mouse = if self.is_mouse_resting {
            event::listen_with(|event, _status, _window| {
                matches!(event, Event::Mouse(mouse::Event::CursorMoved { .. }))
                    .then_some(Message::MouseMoved)
            })
        } else {
            Subscription::none()
        };
        let keys = event::listen_with(|event, _status, _window| {
            let Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(key),
                modifiers,
                repeat,
                ..
            }) = event
            else {
                return None;
            };
            if !modifiers.is_empty() {
                return None;
            }
            match key {
                key::Named::ArrowUp => Some(Message::Previous),
                key::Named::ArrowDown => Some(Message::Next),
                key::Named::PageUp => Some(Message::PageUp),
                key::Named::PageDown => Some(Message::PageDown),
                // Held down, it may be what opened the panel.
                key::Named::Enter if !repeat => Some(Message::Submitted),
                _ => None,
            }
        });
        Subscription::batch([keys, mouse])
    }

    pub fn view(&self) -> Element<'_, Message> {
        let input = text_input(
            "Search files by name, or type > to search actions",
            &self.typed,
        )
        .id(widget::Id::new(INPUT))
        .on_input(Message::Typed)
        .size(theme::BODY)
        .padding([4, 8])
        .style(theme::input(true));

        let entries = self.entries();
        let rows = self.found.iter().enumerate().filter_map(|(index, found)| {
            let entry = entries.get(found.entry)?;
            let label = marked(&entry.label, &found.label).width(Shrink);
            let detail = marked(&entry.detail, &found.detail)
                .size(theme::SMALL)
                .width(Fill)
                .ellipsis(text::Ellipsis::End);
            let label = row![label, detail].spacing(8).align_y(Center).width(Fill);
            let row = item::selectable(
                entry.glyph,
                label.into(),
                entry.shortcut.clone(),
                Some(Message::Picked(index)),
                Some(index == self.selected),
            );
            let row = mouse_area(container(row).center_y(ROW_HEIGHT))
                .on_move(move |_| Message::Pointed(index));
            Some(row.into())
        });
        let hint = if self.found.is_empty() {
            Some(match self.searched() {
                Search::Actions => "No matching actions".to_owned(),
                Search::Files => "No matching files".to_owned(),
            })
        } else {
            (self.more > 0).then(|| format!("{} more. Type to narrow them down.", self.more))
        };
        let hint = hint.map(|hint| {
            container(text(hint).size(theme::SMALL).style(theme::muted)).padding([4, 8])
        });
        let list = scrollable(column(rows))
            .id(widget::Id::new(ROWS))
            .spacing(4);

        column![
            typing(input),
            container(list).height(Shrink.max(HEIGHT)),
            hint
        ]
        .spacing(4)
        .into()
    }
}

/// `text` on one line, with the characters at `places` underlined.
fn marked<'a>(text: &'a str, places: &[usize]) -> text::Rich<'a, (), Message> {
    let mut spans: Vec<text::Span<'a, ()>> = Vec::new();
    let mut start = 0;
    let mut was_marked = false;
    let ends = text
        .char_indices()
        .enumerate()
        .map(|(place, (index, _))| (index, places.binary_search(&place).is_ok()));
    for (index, is_marked) in ends.chain([(text.len(), !was_marked)]) {
        if (is_marked != was_marked || index == text.len()) && index > start {
            let part = span(&text[start..index]);
            spans.push(if was_marked {
                part.underline(true)
            } else {
                part
            });
            start = index;
        }
        was_marked = is_marked;
    }
    rich_text(spans).wrapping(text::Wrapping::None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str) -> Entry {
        let (detail, label) = path.rsplit_once('/').unwrap_or(("", path));
        Entry {
            glyph: None,
            label: label.to_owned(),
            detail: detail.to_owned(),
            shortcut: String::new(),
            pick: Pick::ToggleTime,
        }
    }

    fn state(search: Search) -> State {
        let actions = ["Open Folder", "Open File", "Undo"].map(entry).to_vec();
        let files = ["main.wesl", "shapes/box.wesl", "box/lib.wesl"];
        State::new(search, actions, files.map(entry).to_vec()).0
    }

    fn found(state: &State) -> Vec<&str> {
        (0..state.found.len())
            .filter_map(|index| Some(state.entry(index)?.label.as_str()))
            .collect()
    }

    fn typed(state: &mut State, text: &str) {
        let _ = state.update(Message::Typed(text.to_owned()));
    }

    fn selected(state: &State) -> &str {
        &state.entry(state.selected).unwrap().label
    }

    #[test]
    fn what_the_text_starts_with_tells_what_is_searched() {
        let mut state = state(Search::Actions);
        assert_eq!(found(&state), ["Open Folder", "Open File", "Undo"]);

        typed(&mut state, "");
        assert_eq!(found(&state), ["main.wesl", "box.wesl", "lib.wesl"]);
        typed(&mut state, "> file");
        assert_eq!(found(&state), ["Open File"]);
        typed(&mut state, ">open");
        assert_eq!(found(&state), ["Open Folder", "Open File"]);
        typed(&mut state, ">zzz");
        assert!(found(&state).is_empty());
        assert!(state.update(Message::Submitted).instruction.is_none());
    }

    #[test]
    fn a_name_matches_before_a_directory() {
        let mut state = state(Search::Files);
        typed(&mut state, "box");
        assert_eq!(found(&state), ["box.wesl", "lib.wesl"]);
        assert_eq!(state.found[0].label, [0, 1, 2]);
        assert_eq!(state.found[1].detail, [0, 1, 2]);

        typed(&mut state, "shapes/b");
        assert_eq!(found(&state), ["box.wesl"]);
        assert_eq!(state.found[0].label, [0]);
    }

    #[test]
    fn the_selection_goes_around_and_returns_to_the_best_match() {
        let mut state = state(Search::Files);
        let _ = state.update(Message::Previous);
        assert_eq!(selected(&state), "lib.wesl");
        let _ = state.update(Message::Next);
        assert_eq!(selected(&state), "main.wesl");
        let _ = state.search(Search::Files);
        assert_eq!(selected(&state), "box.wesl", "asking again goes on");

        typed(&mut state, "wesl");
        assert_eq!(state.selected, 0);
        let _ = state.search(Search::Actions);
        assert_eq!(selected(&state), "Open Folder");
    }

    #[test]
    fn a_new_list_keeps_the_selected_file() {
        let mut state = state(Search::Files);
        let _ = state.update(Message::Next);
        let files = ["a.txt", "main.wesl", "shapes/box.wesl"];
        let _ = state.list(files.map(entry).to_vec());
        assert_eq!(selected(&state), "box.wesl");

        let _ = state.list(vec![entry("a.txt")]);
        assert_eq!(selected(&state), "a.txt");
    }

    #[test]
    fn a_resting_mouse_selects_nothing() {
        let mut state = state(Search::Files);
        let _ = state.update(Message::Pointed(2));
        assert_eq!(state.selected, 0);

        let _ = state.update(Message::MouseMoved);
        let _ = state.update(Message::Pointed(2));
        assert_eq!(state.selected, 2);

        typed(&mut state, "w");
        let _ = state.update(Message::Pointed(2));
        assert_eq!(state.selected, 0);
    }

    #[test]
    fn a_long_list_is_cut() {
        let files = (0..MOST + 5).map(|number| entry(&format!("{number}.wesl")));
        let (state, _) = State::new(Search::Files, Vec::new(), files.collect());
        assert_eq!((state.found.len(), state.more), (MOST, 5));
    }
}
