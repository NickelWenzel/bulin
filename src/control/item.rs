//! The entries of a menu.

use iced::widget::{button, container, row, rule, text};
use iced::{Center, Element, Fill, Theme, border};

use super::icon::icon;
use crate::theme;

/// The space before a label, which holds its mark.
const MARK: f32 = 20.0;

/// An entry with the keys that do the same, sending `message`, or disabled without one. `mark` is
/// the icon before its label.
pub fn item<'a, Message: Clone + 'a>(
    mark: Option<char>,
    label: impl text::IntoFragment<'a>,
    shortcut: String,
    message: Option<Message>,
) -> Element<'a, Message> {
    let label = text(label)
        .width(Fill)
        .wrapping(text::Wrapping::None)
        .ellipsis(text::Ellipsis::Middle);
    selectable(mark, label.into(), shortcut, message, None)
}

/// An [`item`] that is highlighted when `is_selected` says so, or while the cursor is over it when
/// that is `None`.
pub fn selectable<'a, Message: Clone + 'a>(
    mark: Option<char>,
    label: Element<'a, Message>,
    shortcut: String,
    message: Option<Message>,
    is_selected: Option<bool>,
) -> Element<'a, Message> {
    let is_enabled = message.is_some();
    let alpha = if is_enabled { 0.7 } else { 0.4 };
    button(
        row![
            container(mark.map(icon)).width(MARK),
            label,
            text(shortcut)
                .size(theme::SMALL)
                .style(move |theme: &Theme| {
                    let palette = theme.palette();
                    let text = if is_selected == Some(true) && is_enabled {
                        palette.primary.base.text
                    } else {
                        palette.background.base.text
                    };
                    text::Style {
                        color: Some(text.scale_alpha(alpha)),
                    }
                }),
        ]
        .align_y(Center),
    )
    .padding([3, 8])
    .style(move |theme: &Theme, status| {
        let palette = theme.palette();
        let text = palette.background.base.text;
        let style = button::Style {
            text_color: text,
            border: border::rounded(theme::RADIUS),
            ..button::Style::default()
        };
        let status = match (status, is_selected) {
            (button::Status::Disabled, _) | (_, None) => status,
            (_, Some(true)) => button::Status::Hovered,
            (_, Some(false)) => button::Status::Active,
        };
        match status {
            button::Status::Active => style,
            button::Status::Hovered | button::Status::Pressed => button::Style {
                background: Some(palette.primary.base.color.into()),
                text_color: palette.primary.base.text,
                ..style
            },
            button::Status::Disabled => button::Style {
                text_color: text.scale_alpha(0.4),
                ..style
            },
        }
    })
    .on_press_maybe(message)
    .into()
}

/// The line between two groups of entries.
pub fn separator<'a, Message: 'a>() -> Element<'a, Message> {
    container(rule::horizontal(1).style(rule::weak))
        .padding([4, 0])
        .into()
}
