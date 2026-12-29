//! bulin's look: a dark and a light theme, the sizes everything is laid out with, and the styles its widgets
//! share, the editor's included.

pub mod system;

use std::sync::LazyLock;

use iced::overlay::menu;
use iced::theme::palette::{self, Pair};
use iced::widget::{button, container, text, text_input};
use iced::{Color, Theme, border, color};

/// The size of text that explains or labels other text.
pub const SMALL: f32 = 12.0;

/// The size of all other text.
pub const BODY: f32 = 13.0;

/// The size of a dialog's title.
pub const TITLE: f32 = 16.0;

/// The rounding of controls.
pub const RADIUS: f32 = 4.0;

/// The height of a field, an icon button and the row holding them.
pub const CONTROL: f32 = 24.0;

/// The padding of a button with a label, which makes it as high as a field.
pub const BUTTON: [f32; 2] = [3.0, 12.0];

static DARK: LazyLock<Theme> = LazyLock::new(|| {
    Theme::custom(
        "bulin dark",
        palette::Seed {
            background: color!(0x1e1e1e),
            text: color!(0xcccccc),
            primary: color!(0x006fc4),
            success: color!(0x73c991),
            warning: color!(0xe2b340),
            danger: color!(0xf48771),
        },
    )
});

static LIGHT: LazyLock<Theme> = LazyLock::new(|| {
    Theme::custom(
        "bulin light",
        palette::Seed {
            background: color!(0xffffff),
            text: color!(0x3b3b3b),
            primary: color!(0x006fc4),
            success: color!(0x2b7a3f),
            warning: color!(0x8a5c00),
            danger: color!(0xc0311a),
        },
    )
});

pub fn theme(is_dark: bool) -> Theme {
    let theme = if is_dark { &DARK } else { &LIGHT };
    Theme::clone(theme)
}

/// The colors of code.
pub fn syntax(is_dark: bool) -> matcha_core::TokenTheme {
    if is_dark {
        matcha_iced::matcha_dark_theme()
    } else {
        matcha_iced::matcha_light_theme()
    }
}

/// The shadow of what floats over the rest of the window.
pub fn shadow(theme: &Theme) -> Color {
    let alpha = if theme.palette().is_dark { 0.4 } else { 0.2 };
    Color::BLACK.scale_alpha(alpha)
}

/// Text that stands back behind the text next to it.
pub fn muted(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.palette().background.base.text.scale_alpha(0.7)),
    }
}

/// The surface of the editor.
pub fn surface(theme: &Theme) -> container::Style {
    container::background(theme.palette().background.base.color)
}

/// The editor's interface: its popups, bars and marks look like the rest of the window. What only
/// an editor has, such as brackets and find results, keeps the editor's own colors.
pub fn editor(theme: &Theme) -> matcha_iced::Style {
    let palette = theme.palette();
    let background = palette.background;
    let mut style = matcha_iced::Style::from_theme(theme);

    // The palette's grays are surfaces, too close to the background to read line numbers in.
    let strength = if palette.is_dark { 0.6 } else { 0.86 };
    style.muted = background.base.color.mix(background.base.text, strength);
    style.chip.background = background.weak.color;

    style.diagnostics.error = palette.danger.base.color;
    style.diagnostics.warning = palette.warning.base.color;

    style.popup.surface = background.weakest.color;
    style.popup.border = background.strong.color;
    style.popup.selected = background.weak.color;

    style.bar.surface = background.weakest.color;
    style.bar.border = background.strong.color;
    style.bar.text = background.base.text;
    style.bar.error = palette.danger.base.color;
    style.bar.field = field(theme);
    style.bar.focus = palette.primary.base.color;
    style.bar.selection = palette.primary.weak.color;
    style
}

/// The lines between the parts of the window.
pub fn line(theme: &Theme) -> container::Style {
    container::background(theme.palette().background.strong.color)
}

/// The surface next to the editor.
pub fn panel(theme: &Theme) -> container::Style {
    container::background(theme.palette().background.weakest.color)
}

/// The surface of something small that floats next to what it is about.
pub fn floating(theme: &Theme) -> container::Style {
    container::Style {
        border: border::rounded(RADIUS)
            .color(theme.palette().background.strong.color)
            .width(1),
        ..panel(theme)
    }
}

/// A key cap, which shows a shortcut.
pub fn key(theme: &Theme) -> container::Style {
    let background = theme.palette().background;
    container::Style {
        border: border::rounded(RADIUS)
            .color(background.strongest.color)
            .width(1),
        ..container::background(background.weak.color)
    }
}

/// The surface of a dialog, floating over everything else.
pub fn dialog(theme: &Theme) -> container::Style {
    let palette = theme.palette();
    container::Style {
        text_color: Some(palette.background.weakest.text),
        border: border::rounded(2.0 * RADIUS)
            .color(palette.background.strong.color)
            .width(1),
        shadow: iced::Shadow {
            color: shadow(theme),
            offset: iced::Vector::new(0.0, 4.0),
            blur_radius: 16.0,
        },
        ..panel(theme)
    }
}

/// The button of what a view is for. There is at most one next to others.
pub fn primary(theme: &Theme, status: button::Status) -> button::Style {
    let primary = theme.palette().primary;
    filled(primary.base, theme, status)
}

pub fn secondary(theme: &Theme, status: button::Status) -> button::Style {
    let background = theme.palette().background;
    let surface = match status {
        button::Status::Hovered => background.strongest,
        button::Status::Active | button::Status::Pressed | button::Status::Disabled => {
            background.strong
        }
    };
    solid(surface, status)
}

/// The button of something that can't be undone.
pub fn danger(theme: &Theme, status: button::Status) -> button::Style {
    filled(danger_surface(theme), theme, status)
}

/// The danger color as a surface: dark enough for light text, where the dark theme's is made to be
/// read as text itself.
fn danger_surface(theme: &Theme) -> Pair {
    let palette = theme.palette();
    if !palette.is_dark {
        return palette.danger.base;
    }
    Pair::new(
        palette::darken(palette.danger.base.color, 0.28),
        palette.background.base.text,
    )
}

/// A button of the color of `pair`, darker under the cursor.
fn filled(pair: Pair, theme: &Theme, status: button::Status) -> button::Style {
    let color = match status {
        button::Status::Hovered => pair.color.mix(theme.palette().background.base.color, 0.15),
        button::Status::Active | button::Status::Pressed | button::Status::Disabled => pair.color,
    };
    solid(Pair { color, ..pair }, status)
}

fn solid(pair: Pair, status: button::Status) -> button::Style {
    let alpha = match status {
        button::Status::Disabled => 0.4,
        button::Status::Active | button::Status::Hovered | button::Status::Pressed => 1.0,
    };
    button::Style {
        background: Some(pair.color.scale_alpha(alpha).into()),
        text_color: pair.text.scale_alpha(alpha),
        border: border::rounded(RADIUS),
        ..button::Style::default()
    }
}

/// A button without a surface until the cursor is over it.
pub fn flat(theme: &Theme, status: button::Status) -> button::Style {
    let background = theme.palette().background;
    let (surface, alpha) = match status {
        button::Status::Active => (None, 1.0),
        button::Status::Hovered => (Some(background.neutral.color), 1.0),
        button::Status::Pressed => (Some(background.strongest.color), 1.0),
        button::Status::Disabled => (None, 0.4),
    };
    button::Style {
        background: surface.map(Into::into),
        text_color: background.base.text.scale_alpha(alpha),
        border: border::rounded(RADIUS),
        ..button::Style::default()
    }
}

/// The options of a field that offers some.
pub fn options(theme: &Theme) -> menu::Style {
    let palette = theme.palette();
    menu::Style {
        background: palette.background.weakest.color.into(),
        selected_text_color: palette.primary.base.text,
        selected_background: palette.primary.base.color.into(),
        ..menu::default(theme)
    }
}

/// Behind the text of a field. On a light surface a gray one would look disabled.
fn field(theme: &Theme) -> Color {
    let palette = theme.palette();
    if palette.is_dark {
        palette.background.weak.color
    } else {
        palette.background.base.color
    }
}

/// A text input, with a red border unless what it holds is `valid`.
pub fn input(valid: bool) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |theme, status| {
        let style = text_input::default(theme, status);
        let palette = theme.palette();
        text_input::Style {
            background: field(theme).into(),
            border: if valid {
                style.border.rounded(RADIUS)
            } else {
                style
                    .border
                    .rounded(RADIUS)
                    .color(palette.danger.base.color)
            },
            ..style
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_readable_on_every_surface() {
        for theme in [theme(true), theme(false)] {
            let palette = theme.palette();
            let pairs = [
                ("base", palette.background.base),
                ("weakest", palette.background.weakest),
                ("weak", palette.background.weak),
                ("strong", palette.background.strong),
                ("strongest", palette.background.strongest),
                ("primary", palette.primary.base),
                ("selected", palette.primary.weak),
                ("danger", danger_surface(&theme)),
            ];
            for (name, pair) in pairs {
                let contrast = pair.color.relative_contrast(pair.text);
                assert!(contrast >= 4.5, "{theme}, {name}: {contrast}");
            }

            let surface = palette.background.weakest.color;
            for (name, swatch) in [
                ("danger", palette.danger),
                ("warning", palette.warning),
                ("success", palette.success),
            ] {
                let contrast = swatch.base.color.relative_contrast(surface);
                assert!(contrast >= 4.5, "{theme}, {name} text: {contrast}");
            }
        }
    }

    #[test]
    fn the_editors_interface_is_readable() {
        for theme in [theme(true), theme(false)] {
            let style = editor(&theme);
            let completion = style.popup.completion;
            for (name, text, surface) in [
                ("line number", style.muted, style.background),
                ("error", style.diagnostics.error, style.background),
                ("warning", style.diagnostics.warning, style.background),
                ("popup", style.popup.text, style.popup.surface),
                ("field", style.bar.text, style.bar.field),
                ("placeholder", style.bar.placeholder, style.bar.field),
                ("selected field text", style.bar.text, style.bar.selection),
                ("no results", style.bar.error, style.bar.surface),
                ("keyword", completion.keyword, style.popup.selected),
                ("type", completion.ty, style.popup.selected),
                ("field name", completion.field, style.popup.selected),
                ("value", completion.value, style.popup.selected),
                ("symbol", completion.symbol, style.popup.selected),
            ] {
                let contrast = text.relative_contrast(surface);
                assert!(contrast >= 4.0, "{theme}, {name}: {contrast}");
            }
        }
    }

    #[test]
    fn code_is_readable_in_both_themes() {
        for is_dark in [true, false] {
            let syntax = syntax(is_dark);
            let background = theme(is_dark).palette().background.base.color;
            for capture in matcha_core::TokenTheme::vocabulary() {
                let Some(span) = syntax.resolve(capture) else {
                    continue;
                };
                let color = Color::from_rgb8(span.fg.r, span.fg.g, span.fg.b);
                let contrast = color.relative_contrast(background);
                assert!(contrast >= 3.0, "dark: {is_dark}, {capture}: {contrast}");
            }
        }
    }
}
