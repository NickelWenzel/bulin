//! The panes of the window and the tabs in them: how they are arranged and what frames them.

pub mod arrangement;

use iced::advanced::widget::operate;
use iced::advanced::widget::operation::{Animation, focusable};
use iced::widget::pane_grid::{
    self, Configuration, Content, Edge, PaneGrid, Region, Target, TitleBar,
};
use iced::widget::{self, column, container, mouse_area, row, rule, scrollable, space, text};
use iced::{Center, Element, Fill, Font, Shrink, Task, Theme, font};

use crate::action::Action;
use crate::control::context::context;
use crate::control::dock::{self, dock, grip};
use crate::control::icon::{self, icon};
use crate::control::item;
use crate::control::reveal::reveal_part;
use crate::control::split::split;
use crate::documents;
use crate::theme;

/// The smallest a pane can be made, in logical pixels.
const MIN_SIZE: f32 = 120.0;

/// The width of the line between two panes, in logical pixels.
const SPACING: f32 = 1.0;

/// The height of a pane's tabs, in logical pixels.
const STRIP: f32 = 28.0;

/// The width the sidebar starts with, in logical pixels.
const SIDEBAR: f32 = 260.0;

/// The smallest the sidebar can be made, which leaves its header readable.
const MIN_SIDEBAR: f32 = 140.0;

/// How close to the line between two panes the cursor can grab it.
const LEEWAY: f32 = 8.0;

/// How far one line of the mouse wheel scrolls the tabs, in logical pixels.
const LINE: f32 = 40.0;

pub struct State {
    panes: pane_grid::State<Group>,
    /// The pane documents open in: the one that last showed a document. It stays when its last tab
    /// closes, unless another pane holds documents.
    home: pane_grid::Pane,
    /// The pane the user turned to last, whose tab the shortcuts are about.
    focused: pane_grid::Pane,
    /// The width of the sidebar, which every folder opens with. A collapsed one comes back with it.
    sidebar: f32,
    is_sidebar_collapsed: bool,
    /// The tab whose menu is open, and the pane it is in.
    menu: Option<(pane_grid::Pane, Tab)>,
    /// The tab the user drags.
    dragged: Option<Tab>,
}

/// The tabs of a pane.
struct Group {
    tabs: Vec<Tab>,
    /// The index of the tab that shows.
    shown: usize,
    /// Names the strip of tabs, to scroll it.
    strip: widget::Id,
}

/// What a tab shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Document(documents::Id),
    Preview,
    Uniforms,
}

/// Which way a tab moves between the panes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// How a tab presents itself.
pub struct Label<'a> {
    pub glyph: char,
    pub name: &'a str,
    /// Where it comes from, when the name alone doesn't tell.
    pub hint: Option<&'a str>,
    /// What sets it apart from a tab of the same name.
    pub place: Option<&'a str>,
    pub is_dirty: bool,
    /// Whether it closes when the next file shows.
    pub is_temporary: bool,

    /// Whether it is the project's shader, or `None` when that says nothing about it.
    pub is_main: Option<bool>,
}

#[derive(Debug, Clone)]
pub enum Message {
    /// The user pressed the mouse button in this pane.
    Pressed(pane_grid::Pane),
    Dragged(pane_grid::DragEvent),
    Resized(pane_grid::ResizeEvent),
    /// The user dragged the sidebar to this width, or shut.
    SidebarResized(Option<f32>),
    Selected(Tab),
    Closed(Tab),
    /// The user double-clicked this tab.
    Kept(Tab),
    /// The user started to drag this tab.
    Grabbed(Tab),
    /// The user dropped the dragged tab, or gave up.
    Dropped(Option<dock::Place>),
    /// The user dropped the dragged tab between the tabs of this pane, before the one with this
    /// index.
    Inserted(pane_grid::Pane, usize),
    /// Open the menu of this tab, or close the open one.
    Menu(Option<(pane_grid::Pane, Tab)>),
    SetMain(documents::Id),
    /// The user turned the wheel over the tabs of this pane, by this far.
    Scrolled(pane_grid::Pane, f32),
}

pub enum Instruction {
    /// The user turned to this document's pane.
    Used(documents::Id),
    /// The user picked this document's tab.
    Selected(documents::Id),
    /// The user picked this document's tab and wants it to stay.
    Keep(documents::Id),
    /// The user wants to close this document, which may have unsaved changes.
    Close(documents::Id),
    /// The user wants this document to be the project's shader.
    SetMain(documents::Id),
    /// The sidebar collapsed, so nothing in it can have the keys.
    SidebarCollapsed,
}

impl Tab {
    fn is_document(self) -> bool {
        matches!(self, Tab::Document(_))
    }

    /// Names the tab in the strip.
    fn id(self) -> widget::Id {
        widget::Id::from(format!("{self:?}"))
    }
}

impl Group {
    fn new(tab: Option<Tab>) -> Self {
        Self {
            tabs: tab.into_iter().collect(),
            shown: 0,
            strip: widget::Id::unique(),
        }
    }

    fn shown(&self) -> Option<Tab> {
        self.tabs.get(self.shown).copied()
    }

    /// Shows `tab` behind the one that shows now.
    fn add(&mut self, tab: Tab) {
        let index = (self.shown + 1).min(self.tabs.len());
        self.tabs.insert(index, tab);
        self.shown = index;
    }

    /// Takes the tabs out that `keep` refuses. When the one that shows goes, the next one shows, or
    /// the last one.
    fn retain(&mut self, keep: impl Fn(Tab) -> bool) {
        let before = self.tabs[..self.shown.min(self.tabs.len())]
            .iter()
            .filter(|tab| keep(**tab))
            .count();
        self.tabs.retain(|tab| keep(*tab));
        self.shown = before.min(self.tabs.len().saturating_sub(1));
    }
}

impl State {
    pub fn new() -> Self {
        let panes = pane_grid::State::with_configuration(Configuration::Split {
            axis: pane_grid::Axis::Vertical,
            ratio: 0.5,
            a: Box::new(Configuration::Pane(Group::new(None))),
            b: Box::new(Configuration::Split {
                axis: pane_grid::Axis::Horizontal,
                ratio: 0.6,
                a: Box::new(Configuration::Pane(Group::new(Some(Tab::Preview)))),
                b: Box::new(Configuration::Pane(Group::new(Some(Tab::Uniforms)))),
            }),
        });
        let home = panes
            .iter()
            .find_map(|(pane, group)| group.tabs.is_empty().then_some(*pane))
            .expect("invariant: the arrangement has a pane for documents");
        Self {
            panes,
            home,
            focused: home,
            sidebar: SIDEBAR,
            is_sidebar_collapsed: false,
            menu: None,
            dragged: None,
        }
    }

    pub fn update(&mut self, message: Message) -> Action<Instruction, Message> {
        match message {
            Message::Pressed(pane) => {
                self.focused = pane;
                match self.panes.get(pane).and_then(Group::shown) {
                    Some(Tab::Document(id)) => {
                        self.home = pane;
                        Action::instruction(Instruction::Used(id))
                    }
                    Some(Tab::Preview | Tab::Uniforms) | None => Action::none(),
                }
            }
            Message::Resized(pane_grid::ResizeEvent { split, ratio }) => {
                self.panes.resize(split, ratio);
                Action::none()
            }
            Message::Dragged(pane_grid::DragEvent::Dropped { pane, target }) => {
                self.panes.drop(pane, target);
                Action::none()
            }
            Message::Dragged(_) => Action::none(),
            Message::SidebarResized(Some(width)) => {
                self.sidebar = width;
                self.is_sidebar_collapsed = false;
                Action::none()
            }
            Message::SidebarResized(None) => self.collapse_sidebar(true),
            Message::Selected(tab) => self.select(tab),
            Message::Closed(tab) => {
                self.menu = None;
                self.close(tab)
            }
            Message::Kept(tab) => match tab {
                Tab::Document(id) => Action::instruction(Instruction::Keep(id)),
                Tab::Preview | Tab::Uniforms => Action::none(),
            },
            Message::Grabbed(tab) => {
                self.dragged = Some(tab);
                Action::none()
            }
            Message::Dropped(place) => {
                let Some(tab) = self.dragged.take() else {
                    return Action::none();
                };
                match place {
                    Some(
                        dock::Place::Strip(pane)
                        | dock::Place::Panes(Target::Pane(pane, Region::Center)),
                    ) => {
                        self.insert(tab, pane, usize::MAX);
                    }
                    Some(dock::Place::Panes(target)) => self.detach(tab, target),
                    None => return Action::none(),
                }
                self.moved(tab)
            }
            Message::Inserted(pane, index) => {
                let Some(tab) = self.dragged.take() else {
                    return Action::none();
                };
                self.insert(tab, pane, index);
                self.moved(tab)
            }
            Message::Menu(menu) => {
                self.menu = menu;
                Action::none()
            }
            Message::SetMain(id) => {
                self.menu = None;
                Action::instruction(Instruction::SetMain(id))
            }
            Message::Scrolled(pane, distance) => match self.panes.get(pane) {
                Some(group) => Action::task(widget::operation::scroll_by(
                    group.strip.clone(),
                    scrollable::AbsoluteOffset {
                        x: distance,
                        y: 0.0,
                    },
                    Animation::Instant,
                )),
                None => Action::none(),
            },
        }
    }

    /// Keeps the tabs in step with the `open` documents: a new one gets a tab where documents open,
    /// and the tab of a closed one goes.
    pub fn follow(&mut self, open: &[documents::Id]) {
        for id in open {
            if self.find(Tab::Document(*id)).is_none()
                && let Some(group) = self.panes.get_mut(self.home)
            {
                group.add(Tab::Document(*id));
            }
        }
        self.retain(|tab| match tab {
            Tab::Document(id) => open.contains(&id),
            Tab::Preview | Tab::Uniforms => true,
        });
    }

    /// Brings `tab` to the front of its pane and turns to it. The preview or the uniforms come back next to each
    /// other, or right of the documents, when they were closed.
    pub fn show(&mut self, tab: Tab) -> Task<Message> {
        if self.find(tab).is_none() {
            let (axis, beside) = match tab {
                // Only an open document has a tab.
                Tab::Document(_) => return Task::none(),
                Tab::Preview => (pane_grid::Axis::Horizontal, self.find(Tab::Uniforms)),
                Tab::Uniforms => (pane_grid::Axis::Horizontal, self.find(Tab::Preview)),
            };
            let (axis, target) = match beside {
                Some((pane, _)) => (axis, pane),
                None => (pane_grid::Axis::Vertical, self.home),
            };
            let added = self.panes.split(axis, target, Group::new(Some(tab)));
            // The preview goes above the uniforms.
            if let (Some((pane, _)), Tab::Preview, pane_grid::Axis::Horizontal) = (added, tab, axis)
            {
                self.panes.swap(pane, target);
            }
        }
        let Some((pane, index)) = self.find(tab) else {
            return Task::none();
        };
        self.focused = pane;
        if tab.is_document() {
            self.home = pane;
        }
        let Some(group) = self.panes.get_mut(pane) else {
            return Task::none();
        };
        group.shown = index;
        reveal_part(group.strip.clone(), tab.id())
    }

    pub fn is_sidebar_collapsed(&self) -> bool {
        self.is_sidebar_collapsed
    }

    /// Collapses the sidebar, or brings it back as wide as it was.
    pub fn collapse_sidebar(&mut self, is_collapsed: bool) -> Action<Instruction, Message> {
        self.is_sidebar_collapsed = is_collapsed;
        if is_collapsed {
            Action::instruction(Instruction::SidebarCollapsed)
        } else {
            Action::none()
        }
    }

    /// Closes the tab that shows in the focused pane.
    pub fn close_shown(&mut self) -> Action<Instruction, Message> {
        match self.panes.get(self.focused).and_then(Group::shown) {
            Some(tab) => self.close(tab),
            None => Action::none(),
        }
    }

    /// Turns to the tab `by` tabs from the one that shows in the focused pane, going around at the
    /// ends.
    pub fn turn(&mut self, by: isize) -> Action<Instruction, Message> {
        let next = self.panes.get(self.focused).and_then(|group| {
            let index = group.shown.checked_add_signed(by);
            index
                .and_then(|index| group.tabs.get(index))
                .or(if by < 0 {
                    group.tabs.last()
                } else {
                    group.tabs.first()
                })
                .copied()
        });
        match next {
            Some(tab) => self.select(tab),
            None => Action::none(),
        }
    }

    /// Turns to the pane with this `number`, counted from one in the order of [`State::order`].
    /// `None` when there are fewer.
    pub fn focus(&mut self, number: usize) -> Option<Action<Instruction, Message>> {
        let pane = *self.order().get(number.checked_sub(1)?)?;
        Some(self.turn_to(pane))
    }

    /// Whether [`State::focus`] finds a pane with this `number`.
    pub fn has_pane(&self, number: usize) -> bool {
        (1..=self.panes.len()).contains(&number)
    }

    /// Moves the tab that shows in the focused pane to the next pane on `side`, in the order of
    /// [`State::order`], or to a new one when there is none. The only tab of the outermost pane
    /// stays, since a new pane would look the same.
    pub fn send(&mut self, side: Side) -> Action<Instruction, Message> {
        let Some(tab) = self.panes.get(self.focused).and_then(Group::shown) else {
            return Action::none();
        };
        let order = self.order();
        let mut following = order.iter().skip_while(|pane| **pane != self.focused);
        let mut preceding = order.iter().rev().skip_while(|pane| **pane != self.focused);
        let (next, edge) = match side {
            Side::Right => (following.nth(1), Edge::Right),
            Side::Left => (preceding.nth(1), Edge::Left),
        };
        match next {
            Some(pane) => self.insert(tab, *pane, usize::MAX),
            None => self.detach(tab, Target::Pane(self.focused, Region::Edge(edge))),
        }
        self.moved(tab)
    }

    /// The panes from left to right and top to bottom, those of one half of a split before those of
    /// the other.
    fn order(&self) -> Vec<pane_grid::Pane> {
        let mut panes = Vec::new();
        let mut ahead = vec![self.panes.layout()];
        while let Some(node) = ahead.pop() {
            match node {
                pane_grid::Node::Split { a, b, .. } => ahead.extend([&**b, &**a]),
                pane_grid::Node::Pane(pane) => panes.push(*pane),
            }
        }
        panes
    }

    /// Turns to `pane` and the tab that shows there.
    fn turn_to(&mut self, pane: pane_grid::Pane) -> Action<Instruction, Message> {
        self.focused = pane;
        match self.panes.get(pane).and_then(Group::shown) {
            Some(tab) => self.select(tab),
            None => Action::none(),
        }
    }

    fn select(&mut self, tab: Tab) -> Action<Instruction, Message> {
        let shown = self.show(tab);
        match tab {
            Tab::Document(id) => Action::task(shown).with_instruction(Instruction::Selected(id)),
            // Typing would go on in the document the user turned away from.
            Tab::Preview | Tab::Uniforms => {
                Action::task(Task::batch([shown, operate(focusable::unfocus())]))
            }
        }
    }

    /// Closes `tab`, unless it is a document, which may have unsaved changes.
    fn close(&mut self, tab: Tab) -> Action<Instruction, Message> {
        match tab {
            Tab::Document(id) => Action::instruction(Instruction::Close(id)),
            Tab::Preview | Tab::Uniforms => {
                self.retain(|open| open != tab);
                self.turn_to(self.focused)
            }
        }
    }

    /// Moves `tab` between the tabs of `pane`, before the one with this `index` or behind them all.
    fn insert(&mut self, tab: Tab, pane: pane_grid::Pane, index: usize) {
        let Some((from, before)) = self.find(tab) else {
            return;
        };
        if let Some(group) = self.panes.get_mut(from) {
            group.retain(|open| open != tab);
        }
        if let Some(group) = self.panes.get_mut(pane) {
            // Taking the tab out moved those behind it.
            let index = if from == pane && before < index {
                index - 1
            } else {
                index
            };
            group.tabs.insert(index.min(group.tabs.len()), tab);
        }
    }

    /// Moves `tab` to a pane of its own at `target`.
    fn detach(&mut self, tab: Tab, target: Target) {
        let Some((from, _)) = self.find(tab) else {
            return;
        };
        let is_alone = self
            .panes
            .get(from)
            .is_some_and(|group| group.tabs.len() == 1);
        let pane = if is_alone {
            // Next to itself it is where it was.
            if matches!(target, Target::Pane(pane, _) if pane == from) {
                return;
            }
            from
        } else {
            if let Some(group) = self.panes.get_mut(from) {
                group.retain(|open| open != tab);
            }
            let group = Group::new(Some(tab));
            match self.panes.split(pane_grid::Axis::Vertical, from, group) {
                Some((pane, _)) => pane,
                None => return,
            }
        };
        self.panes.drop(pane, target);
    }

    /// Takes in that the user moved `tab`, which shows where it is now.
    fn moved(&mut self, tab: Tab) -> Action<Instruction, Message> {
        self.retain(|_| true);
        match tab {
            Tab::Document(id) => {
                Action::task(self.show(tab)).with_instruction(Instruction::Keep(id))
            }
            Tab::Preview | Tab::Uniforms => self.select(tab),
        }
    }

    /// Whether `tab` shows in some pane.
    pub fn is_shown(&self, tab: Tab) -> bool {
        self.panes
            .iter()
            .any(|(_, group)| group.shown() == Some(tab))
    }

    /// The pane `tab` is in, and its index there.
    fn find(&self, tab: Tab) -> Option<(pane_grid::Pane, usize)> {
        self.panes.iter().find_map(|(pane, group)| {
            let index = group.tabs.iter().position(|open| *open == tab)?;
            Some((*pane, index))
        })
    }

    /// Takes out the tabs `keep` refuses and the panes that leaves empty.
    fn retain(&mut self, keep: impl Fn(Tab) -> bool) {
        for (_, group) in self.panes.iter_mut() {
            group.retain(&keep);
        }

        let has_documents = |group: &Group| group.tabs.iter().any(|tab| tab.is_document());
        if !self.panes.get(self.home).is_some_and(has_documents)
            && let Some((pane, _)) = self.panes.iter().find(|(_, group)| has_documents(group))
        {
            self.home = *pane;
        }
        let empty: Vec<_> = self
            .panes
            .iter()
            .filter(|(pane, group)| group.tabs.is_empty() && **pane != self.home)
            .map(|(pane, _)| *pane)
            .collect();
        for pane in empty {
            self.panes.close(pane);
        }
        if self.panes.get(self.focused).is_none() {
            self.focused = self.home;
        }
    }

    /// The panes with their tabs, which `label` presents, above the `body` of the one that shows. A
    /// tab can be dragged to another place.
    /// The pane documents open in shows `empty` while it has no tab.
    pub fn view<'a, T: Clone + 'a>(
        &'a self,
        label: impl Fn(Tab) -> Label<'a>,
        body: impl Fn(Tab) -> Element<'a, T>,
        empty: impl Fn() -> Element<'a, T>,
        on_message: fn(Message) -> T,
    ) -> Element<'a, T> {
        let panes = PaneGrid::new(&self.panes, move |pane, group, _| {
            let tabs = group.tabs.iter().enumerate().map(|(index, tab)| {
                let front = (index == group.shown).then_some(pane == self.focused);
                let face = view_tab(pane, *tab, front, label(*tab));
                let on_drop = self
                    .dragged
                    .map(|_| move |behind| Message::Inserted(pane, index + usize::from(behind)));
                Element::from(grip(face, Message::Grabbed(*tab), on_drop)).map(on_message)
            });
            let strip = scrollable(row(tabs))
                .id(group.strip.clone())
                .direction(scrollable::Direction::Horizontal(
                    scrollable::Scrollbar::hidden(),
                ))
                .width(Shrink);
            let strip = mouse_area(strip).on_scroll(move |delta| {
                // Tabs lie side by side, so an ordinary wheel moves them sideways.
                let distance = match delta {
                    iced::mouse::ScrollDelta::Lines { x, y } => -(x + y) * LINE,
                    iced::mouse::ScrollDelta::Pixels { x, y } => -(x + y),
                };
                on_message(Message::Scrolled(pane, distance))
            });
            let menu = self
                .menu
                .filter(|(at, _)| *at == pane)
                .map(|(_, tab)| view_menu(tab, label(tab).is_main).map(on_message));
            let strip = context(strip, menu, on_message(Message::Menu(None)));
            // What the strip leaves free of the bar drags the pane.
            let strip = row![space().height(STRIP), strip];
            Content::new(group.shown().map_or_else(&empty, &body))
                .title_bar(TitleBar::new(strip).style(theme::panel))
                .style(theme::surface)
        })
        .spacing(SPACING)
        .min_size(MIN_SIZE)
        .on_click(move |pane| on_message(Message::Pressed(pane)))
        .on_drag(move |event| on_message(Message::Dragged(event)))
        .on_resize(LEEWAY, move |event| on_message(Message::Resized(event)));

        let regions = |size| {
            let regions = self.panes.layout().pane_regions(SPACING, MIN_SIZE, size);
            regions.into_iter().collect()
        };
        let on_drop = self
            .dragged
            .map(|_| move |place| on_message(Message::Dropped(place)));
        dock(panes, regions, STRIP, on_drop).into()
    }

    /// `sidebar` next to `panes` unless it is collapsed, sending `on_message` when the user drags the
    /// line between them.
    pub fn beside<'a, T: 'a>(
        &self,
        sidebar: impl Into<Element<'a, T>>,
        panes: impl Into<Element<'a, T>>,
        on_message: fn(Message) -> T,
    ) -> Element<'a, T> {
        // The panes keep room for two next to each other.
        let min = [MIN_SIDEBAR, 2.0 * MIN_SIZE];
        let width = (!self.is_sidebar_collapsed).then_some(self.sidebar);
        split(sidebar, panes, width, min, move |width| {
            on_message(Message::SidebarResized(width))
        })
        .into()
    }
}

/// What the menu of `tab` offers.
fn view_menu<'a>(tab: Tab, is_main: Option<bool>) -> Element<'a, Message> {
    let set_main = match (tab, is_main) {
        (Tab::Document(id), Some(false)) => Some(item::item(
            None,
            "Set as Main",
            String::new(),
            Some(Message::SetMain(id)),
        )),
        (Tab::Document(_), Some(true) | None) | (Tab::Preview | Tab::Uniforms, _) => None,
    };
    let close = item::item(None, "Close", String::new(), Some(Message::Closed(tab)));
    column![set_main, close].width(180).padding(4).into()
}

/// The tab `tab` of `pane` in its strip. `front` is `None` unless it shows, and then whether its
/// pane is the focused one.
fn view_tab(
    pane: pane_grid::Pane,
    tab: Tab,
    front: Option<bool>,
    label: Label<'_>,
) -> Element<'_, Message> {
    let is_shown = front.is_some();
    let mark = label
        .is_dirty
        .then(|| text("•").size(theme::BODY).line_height(1.0));
    let beside = |words| {
        text(words)
            .size(theme::SMALL)
            .style(theme::muted)
            .wrapping(text::Wrapping::None)
    };

    let content = row![
        icon(label.glyph).size(14),
        text(label.name)
            .size(theme::SMALL)
            .font(Font {
                style: if label.is_temporary {
                    font::Style::Italic
                } else {
                    font::Style::Normal
                },
                ..Font::DEFAULT
            })
            .wrapping(text::Wrapping::None),
        label.place.map(beside),
        (label.is_main == Some(true)).then(|| beside("main")),
        mark,
        icon::button(icon::CLOSE, "Close", Some(Message::Closed(tab))),
    ]
    .spacing(6)
    .align_y(Center)
    .height(Fill)
    .padding(iced::Padding {
        left: 10.0,
        right: 4.0,
        ..iced::Padding::ZERO
    });
    // The tab that shows carries on into what it shows, under a line that has the accent color in
    // the focused pane.
    let accent = container(space()).width(Fill).height(2);
    let accent = accent.style(move |theme: &Theme| match front {
        Some(true) => container::background(theme.palette().primary.base.color),
        Some(false) => theme::line(theme),
        None => container::Style::default(),
    });
    let face = container(widget::stack![content, accent])
        .id(tab.id())
        .height(STRIP)
        .style(move |theme: &Theme| container::Style {
            text_color: if is_shown {
                Some(theme.palette().background.base.text)
            } else {
                theme::muted(theme).color
            },
            ..if is_shown {
                theme::surface(theme)
            } else {
                theme::panel(theme)
            }
        });
    let face = mouse_area(face)
        .on_press(Message::Selected(tab))
        .on_double_click(Message::Kept(tab))
        .on_middle_press(Message::Closed(tab))
        .on_right_press(Message::Menu(Some((pane, tab))));
    let face: Element<'_, Message> = match label.hint {
        Some(hint) => icon::hint(face, hint),
        None => face.into(),
    };
    row![
        face,
        container(rule::vertical(1).style(rule::weak)).height(STRIP)
    ]
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tabs of each pane, sorted, `[]` being an empty pane.
    fn tabs(state: &State) -> Vec<String> {
        let mut tabs: Vec<_> = state
            .panes
            .iter()
            .map(|(_, group)| format!("{:?}", group.tabs))
            .collect();
        tabs.sort();
        tabs
    }

    fn id(number: u64) -> documents::Id {
        documents::Id::numbered(number)
    }

    /// The default arrangement with documents 1 to `count`.
    fn with_documents(count: u64) -> (State, Vec<documents::Id>) {
        let mut state = State::new();
        let open: Vec<_> = (1..=count).map(id).collect();
        state.follow(&open);
        (state, open)
    }

    #[test]
    fn documents_open_next_to_each_other() {
        let (state, _) = with_documents(2);
        let (first, index) = state.find(Tab::Document(id(1))).unwrap();
        assert_eq!(index, 0);
        assert_eq!(state.find(Tab::Document(id(2))), Some((first, 1)));
        assert!(state.is_shown(Tab::Document(id(2))));
        assert!(!state.is_shown(Tab::Document(id(1))));
        assert_eq!(state.panes.len(), 3);
    }

    #[test]
    fn closing_the_tab_that_shows_shows_its_neighbor() {
        let (mut state, _) = with_documents(3);
        let _ = state.show(Tab::Document(id(2)));

        state.follow(&[id(1), id(3)]);
        assert!(state.is_shown(Tab::Document(id(3))));
        state.follow(&[id(1)]);
        assert!(state.is_shown(Tab::Document(id(1))));
    }

    #[test]
    fn closing_a_tab_behind_keeps_the_one_that_shows() {
        let (mut state, _) = with_documents(3);
        let _ = state.show(Tab::Document(id(2)));

        state.follow(&[id(2), id(3)]);
        assert!(state.is_shown(Tab::Document(id(2))));
        state.follow(&[id(2)]);
        assert!(state.is_shown(Tab::Document(id(2))));
    }

    #[test]
    fn the_documents_pane_stays_without_documents() {
        let (mut state, _) = with_documents(1);
        state.follow(&[]);
        assert_eq!(tabs(&state), ["[Preview]", "[Uniforms]", "[]"]);

        for tab in [Tab::Preview, Tab::Uniforms] {
            let _ = state.update(Message::Closed(tab));
        }
        assert_eq!(tabs(&state), ["[]"]);

        state.follow(&[id(7)]);
        assert!(state.is_shown(Tab::Document(id(7))));
    }

    #[test]
    fn closed_views_come_back_in_place() {
        for (closed, tab) in [
            (vec![Tab::Preview], Tab::Preview),
            (vec![Tab::Uniforms], Tab::Uniforms),
            (vec![Tab::Preview, Tab::Uniforms], Tab::Preview),
        ] {
            let (mut state, _) = with_documents(1);
            for tab in &closed {
                let _ = state.update(Message::Closed(*tab));
            }
            assert!(!state.is_shown(tab), "{closed:?}");
            assert_eq!(state.panes.len(), 3 - closed.len(), "{closed:?}");

            let _ = state.show(tab);
            assert!(state.is_shown(tab), "{closed:?}");
            assert_eq!(state.panes.len(), 4 - closed.len(), "{closed:?}");
        }
    }

    #[test]
    fn the_preview_comes_back_above_the_uniforms() {
        let (mut state, _) = with_documents(1);
        let _ = state.update(Message::Closed(Tab::Preview));
        let _ = state.show(Tab::Preview);

        let regions =
            state
                .panes
                .layout()
                .pane_regions(1.0, MIN_SIZE, iced::Size::new(1000.0, 800.0));
        let region = |tab| regions[&state.find(tab).unwrap().0];
        assert!(region(Tab::Preview).y < region(Tab::Uniforms).y);
        assert_eq!(region(Tab::Preview).x, region(Tab::Uniforms).x);
        assert!(region(Tab::Document(id(1))).x < region(Tab::Preview).x);
    }

    #[test]
    fn showing_an_open_view_adds_none() {
        let (mut state, _) = with_documents(1);
        let _ = state.show(Tab::Preview);
        assert_eq!(state.panes.len(), 3);
    }

    #[test]
    fn turning_to_a_document_tells_which() {
        let (mut state, _) = with_documents(2);
        let action = state.update(Message::Selected(Tab::Document(id(1))));
        assert!(matches!(action.instruction, Some(Instruction::Selected(used)) if used == id(1)));

        let (pane, _) = state.find(Tab::Document(id(1))).unwrap();
        let action = state.update(Message::Pressed(pane));
        assert!(matches!(action.instruction, Some(Instruction::Used(used)) if used == id(1)));

        let action = state.update(Message::Selected(Tab::Preview));
        assert!(action.instruction.is_none());
    }

    /// The indexes of the documents in the pane of document 1, in the order of their tabs.
    fn order(state: &State) -> Vec<documents::Id> {
        let (pane, _) = state.find(Tab::Document(id(1))).unwrap();
        state
            .panes
            .get(pane)
            .unwrap()
            .tabs
            .iter()
            .map(|tab| match tab {
                Tab::Document(id) => *id,
                other => panic!("{other:?} among the documents"),
            })
            .collect()
    }

    fn drag(state: &mut State, tab: Tab, drop: Message) -> Action<Instruction, Message> {
        let _ = state.update(Message::Grabbed(tab));
        state.update(drop)
    }

    #[test]
    fn a_tab_moves_along_its_strip() {
        for (from, to, order_after) in [
            (1, 0, [1, 2, 3]),
            (1, 1, [1, 2, 3]),
            (1, 2, [2, 1, 3]),
            (1, 3, [2, 3, 1]),
            (3, 0, [3, 1, 2]),
            (3, 2, [1, 2, 3]),
            (2, 3, [1, 3, 2]),
        ] {
            let (mut state, _) = with_documents(3);
            let tab = Tab::Document(id(from));
            let (pane, _) = state.find(tab).unwrap();
            let _ = drag(&mut state, tab, Message::Inserted(pane, to));

            assert_eq!(order(&state), order_after.map(id), "{from} before {to}");
            assert!(state.is_shown(tab), "{from} before {to}");
        }
    }

    #[test]
    fn turning_goes_around_the_strip() {
        let (mut state, _) = with_documents(3);
        let _ = state.update(Message::Selected(Tab::Document(id(1))));
        let mut turn = |by| match state.turn(by).instruction {
            Some(Instruction::Selected(id)) => id,
            _ => panic!("a document shows"),
        };

        assert_eq!([turn(1), turn(1), turn(1)], [id(2), id(3), id(1)]);
        assert_eq!([turn(-1), turn(-1)], [id(3), id(2)]);
    }

    #[test]
    fn closing_what_shows_asks_for_a_document_and_closes_the_preview() {
        let (mut state, _) = with_documents(1);
        let action = state.close_shown();
        assert!(matches!(action.instruction, Some(Instruction::Close(open)) if open == id(1)));

        let (pane, _) = state.find(Tab::Document(id(1))).unwrap();
        let _ = drag(
            &mut state,
            Tab::Preview,
            Message::Dropped(Some(dock::Place::Strip(pane))),
        );
        let action = state.close_shown();
        assert!(
            matches!(action.instruction, Some(Instruction::Selected(shown)) if shown == id(1)),
            "the user goes on in the document behind it"
        );

        assert!(state.find(Tab::Preview).is_none());
        assert!(state.is_shown(Tab::Document(id(1))));
    }

    /// What shows in each pane, in the order their numbers have.
    fn shown(state: &State) -> Vec<Option<Tab>> {
        let order = state.order();
        order
            .iter()
            .map(|pane| state.panes.get(*pane).unwrap().shown())
            .collect()
    }

    #[test]
    fn panes_are_focused_by_their_number() {
        let (mut state, _) = with_documents(1);
        let document = Tab::Document(id(1));
        assert_eq!(
            shown(&state),
            [Some(document), Some(Tab::Preview), Some(Tab::Uniforms)]
        );

        for (number, tab) in [(3, Tab::Uniforms), (2, Tab::Preview), (1, document)] {
            let _ = state.focus(number);
            assert_eq!(state.find(tab).unwrap().0, state.focused, "{number}");
        }
        for number in [0, 4, 9] {
            let _ = state.focus(number);
            assert_eq!(state.find(document).unwrap().0, state.focused, "{number}");
        }

        let _ = state.focus(2);
        let _ = state.close_shown();
        assert!(state.find(Tab::Preview).is_none());
        assert_eq!(state.find(document).unwrap().0, state.focused);
    }

    #[test]
    fn a_tab_is_sent_from_pane_to_pane() {
        let (mut state, _) = with_documents(2);
        let [first, second] = [Tab::Document(id(1)), Tab::Document(id(2))];

        let action = state.send(Side::Right);
        assert!(matches!(action.instruction, Some(Instruction::Keep(sent)) if sent == id(2)));
        assert_eq!(
            shown(&state),
            [Some(first), Some(second), Some(Tab::Uniforms)],
            "in front of the preview"
        );
        let _ = state.send(Side::Right);
        assert_eq!(
            shown(&state),
            [Some(first), Some(Tab::Preview), Some(second)]
        );
        let _ = state.send(Side::Right);
        assert_eq!(
            shown(&state),
            [
                Some(first),
                Some(Tab::Preview),
                Some(Tab::Uniforms),
                Some(second)
            ],
            "a new pane at the end"
        );

        let before = format!("{:?}", state.panes.layout());
        let _ = state.send(Side::Right);
        assert_eq!(format!("{:?}", state.panes.layout()), before);

        for _ in 0..3 {
            let _ = state.send(Side::Left);
        }
        assert_eq!(state.panes.len(), 3, "its pane went with it");
        let _ = state.send(Side::Left);
        assert_eq!(
            shown(&state),
            [
                Some(second),
                Some(first),
                Some(Tab::Preview),
                Some(Tab::Uniforms)
            ],
            "a new pane at the start"
        );
    }

    #[test]
    fn a_tab_moves_to_another_pane() {
        let (mut state, _) = with_documents(2);
        let (preview, _) = state.find(Tab::Preview).unwrap();
        let tab = Tab::Document(id(1));
        let place = dock::Place::Panes(Target::Pane(preview, Region::Center));

        let action = drag(&mut state, tab, Message::Dropped(Some(place)));

        assert!(matches!(action.instruction, Some(Instruction::Keep(used)) if used == id(1)));
        assert_eq!(state.find(tab), Some((preview, 1)));
        assert!(state.is_shown(tab));
        assert!(
            state.is_shown(Tab::Document(id(2))),
            "its neighbor shows now"
        );
        assert_eq!(state.panes.len(), 3);

        state.follow(&[id(1), id(2), id(3)]);
        let (pane, _) = state.find(Tab::Document(id(3))).unwrap();
        assert_eq!(pane, preview, "documents open where one was used last");
    }

    #[test]
    fn a_pane_closes_when_its_last_tab_moves_away() {
        let (mut state, _) = with_documents(1);
        let (pane, _) = state.find(Tab::Document(id(1))).unwrap();
        for tab in [Tab::Preview, Tab::Uniforms] {
            let _ = drag(
                &mut state,
                tab,
                Message::Dropped(Some(dock::Place::Strip(pane))),
            );
        }
        assert_eq!(state.panes.len(), 1);

        let _ = state.show(Tab::Document(id(1)));
        assert!(state.is_shown(Tab::Document(id(1))));
    }

    #[test]
    fn a_tab_at_the_side_of_a_pane_splits_it() {
        for (edge, is_first) in [
            (pane_grid::Edge::Left, true),
            (pane_grid::Edge::Top, true),
            (pane_grid::Edge::Right, false),
            (pane_grid::Edge::Bottom, false),
        ] {
            let (mut state, _) = with_documents(2);
            let (pane, _) = state.find(Tab::Document(id(1))).unwrap();
            let target = Target::Pane(pane, Region::Edge(edge));
            let place = dock::Place::Panes(target);
            let _ = drag(
                &mut state,
                Tab::Document(id(1)),
                Message::Dropped(Some(place)),
            );

            assert_eq!(state.panes.len(), 4, "{edge:?}");
            let size = iced::Size::new(1000.0, 800.0);
            let regions = state.panes.layout().pane_regions(SPACING, MIN_SIZE, size);
            let place = |number| {
                let region = regions[&state.find(Tab::Document(id(number))).unwrap().0];
                region.x + region.y
            };
            assert_eq!(place(1) < place(2), is_first, "{edge:?}");
        }
    }

    #[test]
    fn the_only_tab_of_a_pane_stays_when_dropped_beside_itself() {
        let (mut state, _) = with_documents(1);
        let (pane, _) = state.find(Tab::Preview).unwrap();
        let before = format!("{:?}", state.panes.layout());
        let target = Target::Pane(pane, Region::Edge(pane_grid::Edge::Left));
        let place = dock::Place::Panes(target);
        let _ = drag(&mut state, Tab::Preview, Message::Dropped(Some(place)));

        assert_eq!(format!("{:?}", state.panes.layout()), before);
    }

    #[test]
    fn a_tab_at_the_edge_of_the_window_takes_a_side() {
        let (mut state, _) = with_documents(2);
        let place = dock::Place::Panes(Target::Edge(pane_grid::Edge::Left));
        for tab in [Tab::Document(id(1)), Tab::Preview] {
            let _ = drag(&mut state, tab, Message::Dropped(Some(place)));
        }

        let size = iced::Size::new(1000.0, 800.0);
        let regions = state.panes.layout().pane_regions(SPACING, MIN_SIZE, size);
        let preview = regions[&state.find(Tab::Preview).unwrap().0];
        assert_eq!((preview.x, preview.height), (0.0, 800.0));
        assert_eq!(state.panes.len(), 4);
    }

    #[test]
    fn a_drag_that_is_given_up_moves_nothing() {
        let (mut state, _) = with_documents(2);
        let before = tabs(&state);
        let _ = drag(&mut state, Tab::Preview, Message::Dropped(None));
        assert_eq!(tabs(&state), before);
        assert!(state.dragged.is_none());
    }

    #[test]
    fn a_document_closed_while_it_is_dragged_stays_closed() {
        let (mut state, _) = with_documents(2);
        let (preview, _) = state.find(Tab::Preview).unwrap();
        let _ = state.update(Message::Grabbed(Tab::Document(id(1))));
        state.follow(&[id(2)]);
        let _ = state.update(Message::Dropped(Some(dock::Place::Strip(preview))));
        assert!(state.find(Tab::Document(id(1))).is_none());
    }
}
