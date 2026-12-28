//! The panes of the window: how they are arranged and what frames them.

use iced::widget::pane_grid::{self, Configuration, Content, PaneGrid, TitleBar};
use iced::widget::text;
use iced::{Element, Theme};

use crate::control::split::split;
use crate::theme;

/// The smallest a pane can be made, in logical pixels.
const MIN_SIZE: f32 = 120.0;

/// The width the sidebar starts with, in logical pixels.
const SIDEBAR: f32 = 260.0;

/// The smallest the sidebar can be made, which leaves its header readable.
const MIN_SIDEBAR: f32 = 140.0;

/// How close to the line between two panes the cursor can grab it.
const LEEWAY: f32 = 8.0;

pub struct State {
    panes: pane_grid::State<Pane>,
    /// The width of the sidebar, which every folder opens with.
    sidebar: f32,
}

#[derive(Debug, Clone)]
pub enum Message {
    Dragged(pane_grid::DragEvent),
    Resized(pane_grid::ResizeEvent),
    /// The user dragged the sidebar to this width.
    SidebarResized(f32),
}

/// What a pane shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    Editor,
    Preview,
    Uniforms,
}

impl State {
    pub fn new() -> Self {
        Self {
            sidebar: SIDEBAR,
            panes: pane_grid::State::with_configuration(Configuration::Split {
                axis: pane_grid::Axis::Vertical,
                ratio: 0.5,
                a: Box::new(Configuration::Pane(Pane::Editor)),
                b: Box::new(Configuration::Split {
                    axis: pane_grid::Axis::Horizontal,
                    ratio: 0.6,
                    a: Box::new(Configuration::Pane(Pane::Preview)),
                    b: Box::new(Configuration::Pane(Pane::Uniforms)),
                }),
            }),
        }
    }

    pub fn update(&mut self, message: Message) {
        match message {
            Message::Resized(pane_grid::ResizeEvent { split, ratio }) => {
                self.panes.resize(split, ratio);
            }
            Message::Dragged(pane_grid::DragEvent::Dropped { pane, target }) => {
                self.panes.drop(pane, target);
            }
            Message::Dragged(_) => {}
            Message::SidebarResized(width) => self.sidebar = width,
        }
    }

    /// The panes as `view` frames them, sending `on_message` when the user drags one by its title
    /// or the line between two.
    pub fn view<'a, T: 'a>(
        &'a self,
        view: impl Fn(Pane) -> Content<'a, T>,
        on_message: fn(Message) -> T,
    ) -> PaneGrid<'a, T> {
        pane_grid::PaneGrid::new(&self.panes, move |_, pane, _| view(*pane))
            .spacing(1)
            .min_size(MIN_SIZE)
            .on_drag(move |event| on_message(Message::Dragged(event)))
            .on_resize(LEEWAY, move |event| on_message(Message::Resized(event)))
    }

    /// `sidebar` next to `panes`, sending `on_message` when the user drags the line between them.
    pub fn beside<'a, T: 'a>(
        &self,
        sidebar: impl Into<Element<'a, T>>,
        panes: impl Into<Element<'a, T>>,
        on_message: fn(Message) -> T,
    ) -> Element<'a, T> {
        // The panes keep room for two next to each other.
        let min = [MIN_SIDEBAR, 2.0 * MIN_SIZE];
        split(sidebar, panes, self.sidebar, min, move |width| {
            on_message(Message::SidebarResized(width))
        })
        .into()
    }
}

/// A pane showing `body` below a bar with its `title` and `controls`.
pub fn pane<'a, T: 'a>(
    title: impl text::IntoFragment<'a>,
    controls: Option<Element<'a, T>>,
    body: impl Into<Element<'a, T>>,
) -> Content<'a, T> {
    let title = text(title)
        .size(theme::SMALL)
        .style(|theme: &Theme| theme::muted(theme))
        .height(theme::CONTROL)
        .align_y(iced::Center)
        .wrapping(text::Wrapping::None)
        .ellipsis(text::Ellipsis::End);
    let bar = TitleBar::new(title).padding([2, 8]).style(theme::panel);
    let bar = match controls {
        Some(controls) => bar
            .controls(pane_grid::Controls::new(controls))
            .always_show_controls(),
        None => bar,
    };
    Content::new(body).title_bar(bar).style(theme::surface)
}
