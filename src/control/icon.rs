//! Icons from the Codicon font, which the editor needs too and `main` loads with its fonts.

use iced::Theme;
use iced::widget::text;
use matcha_iced::CODICON;

pub const CHECK: char = '\u{eab2}';
pub const CHEVRON_DOWN: char = '\u{eab4}';
pub const CHEVRON_RIGHT: char = '\u{eab6}';

/// The icon `glyph`, one of this module's constants, as large as the text around it needs.
pub fn icon<'a>(glyph: char) -> text::Text<'a, Theme> {
    text(glyph).font(CODICON).size(16).line_height(1.0)
}
