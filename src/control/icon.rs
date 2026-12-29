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
pub const CODE: char = '\u{eae9}';
pub const COMPASS: char = '\u{ebd5}';
pub const DISCARD: char = '\u{eae2}';
#[cfg(target_arch = "wasm32")]
pub const EDIT: char = '\u{ea73}';
pub const ERROR: char = '\u{ea87}';
pub const FILE: char = '\u{ea7b}';
pub const FOLDER: char = '\u{ea83}';
pub const FOLDER_OPENED: char = '\u{eaf7}';
pub const GEAR: char = '\u{eaf8}';
pub const INFO: char = '\u{ea74}';
pub const MOVE: char = '\u{eb22}';
pub const NEW_FILE: char = '\u{ea7f}';
pub const NEW_FOLDER: char = '\u{ea80}';
pub const PAUSE: char = '\u{ead1}';
pub const PLAY: char = '\u{ead3}';
pub const PREVIEW: char = '\u{eb2f}';
pub const RESTART: char = '\u{ead2}';
#[cfg(target_arch = "wasm32")]
pub const TRASH: char = '\u{ea81}';
pub const STAR: char = '\u{eb59}';
pub const SETTINGS: char = '\u{eb52}';
pub const UNBIND: char = '\u{eabd}';
pub const WARNING: char = '\u{ea6c}';
pub const WINDOW_CLOSE: char = '\u{eab8}';
pub const WINDOW_MAXIMIZE: char = '\u{eab9}';
pub const WINDOW_MINIMIZE: char = '\u{eaba}';
pub const WINDOW_RESTORE: char = '\u{eabb}';

/// The glyph of a file called `name`.
pub fn file(name: &str) -> char {
    match name.rsplit_once('.') {
        Some((_, "wesl" | "wgsl")) => CODE,
        Some((_, "toml" | "json")) => GEAR,
        Some(_) | None => FILE,
    }
}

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
