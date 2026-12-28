//! The frame every dialog shares.

use iced::widget::{column, container, row, space, stack, text};
use iced::{Center, Element, Fill, padding};

use crate::theme;

/// The height of the actions.
const ACTIONS: f32 = theme::CONTROL;

/// A dialog showing `body` below its `title`, with the `actions` that end it at the bottom right.
/// `aside` holds actions that shouldn't be taken for one of those.
pub fn dialog<'a, Message: 'a>(
    title: &'a str,
    body: impl Into<Element<'a, Message>>,
    aside: impl Into<Element<'a, Message>>,
    actions: impl Into<Element<'a, Message>>,
) -> container::Container<'a, Message> {
    let content = column![text(title).size(theme::TITLE), body.into()].spacing(16);
    let actions = row![aside.into(), space::horizontal(), actions.into()].align_y(Center);
    // The body gives way in a small window, so the actions keep their room below it.
    container(stack![
        container(content)
            .width(Fill)
            .padding(padding::bottom(ACTIONS + 16.0)),
        container(actions).align_bottom(Fill),
    ])
    .padding(16)
    .style(theme::dialog)
}
