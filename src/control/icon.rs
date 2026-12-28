//! Icons from the Codicon font, which the editor needs too and `main` loads with its fonts.

use iced::time::Duration;
use iced::widget::{self, container, text, tooltip};
use iced::{Element, Theme};
use matcha_iced::CODICON;

use crate::theme;

pub const ADD: char = '\u{ea60}';
pub const CHECK: char = '\u{eab2}';
pub const CHEVRON_DOWN: char = '\u{eab4}';
pub const CHEVRON_RIGHT: char = '\u{eab6}';
pub const CLOSE: char = '\u{ea76}';
pub const COMPASS: char = '\u{ebd5}';
pub const ERROR: char = '\u{ea87}';
pub const INFO: char = '\u{ea74}';
pub const MOVE: char = '\u{eb22}';
pub const PAUSE: char = '\u{ead1}';
pub const PLAY: char = '\u{ead3}';
pub const RESTART: char = '\u{ead2}';
pub const WARNING: char = '\u{ea6c}';

/// The icon `glyph`, one of this module's constants.
pub fn icon<'a>(glyph: char) -> text::Text<'a, Theme> {
    text(glyph).font(CODICON).size(16).line_height(1.0)
}

/// A square button showing `glyph`, with `tip` saying what it does. It sends `message`, or is
/// disabled without one.
pub fn button<'a, Message: Clone + 'a>(
    glyph: char,
    tip: &'a str,
    message: Option<Message>,
) -> Element<'a, Message> {
    let button = widget::button(icon(glyph).center())
        .padding((theme::CONTROL - 16.0) / 2.0)
        .style(theme::flat)
        .on_press_maybe(message);
    hint(button, tip)
}

/// `content` with `tip` shown next to it once the cursor rests on it.
pub fn hint<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    tip: impl text::IntoFragment<'a>,
) -> Element<'a, Message> {
    let tip = container(text(tip).size(theme::SMALL))
        .padding([3, 8])
        .style(theme::floating);
    tooltip(content, tip, tooltip::Position::Bottom)
        .gap(4)
        .delay(Duration::from_millis(500))
        .into()
}
