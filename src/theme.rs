//! bulin's look: one dark theme, the sizes everything is laid out with, and the styles its widgets
//! share. The surfaces and the accent match the editor's own find bar and popups, whose colors are
//! fixed.

use std::sync::LazyLock;

use iced::theme::palette::{self, Pair};
use iced::widget::{button, container, text_input};
use iced::{Color, Theme, border, color};

/// The size of text that explains or labels other text.
pub const SMALL: f32 = 12.0;

/// The size of all other text.
pub const BODY: f32 = 13.0;

/// The size of a dialog's title.
#[cfg(target_arch = "wasm32")]
pub const TITLE: f32 = 16.0;

/// The rounding of controls.
pub const RADIUS: f32 = 4.0;

/// The height of a field, an icon button and the row holding them.
pub const CONTROL: f32 = 24.0;

static THEME: LazyLock<Theme> = LazyLock::new(|| {
    Theme::custom(
        "bulin",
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

pub fn theme() -> Theme {
    THEME.clone()
}

/// The surface next to the editor.
pub fn panel(theme: &Theme) -> container::Style {
    container::background(theme.palette().background.weakest.color)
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
            color: Color::BLACK.scale_alpha(0.4),
            offset: iced::Vector::new(0.0, 4.0),
            blur_radius: 16.0,
        },
        ..panel(theme)
    }
}

/// The button of what a view is for. There is at most one next to others.
pub fn primary(theme: &Theme, status: button::Status) -> button::Style {
    let primary = theme.palette().primary;
    filled(primary.base, primary.strong, status)
}

pub fn secondary(theme: &Theme, status: button::Status) -> button::Style {
    let background = theme.palette().background;
    filled(background.strong, background.strongest, status)
}

/// The button of something that can't be undone.
pub fn danger(theme: &Theme, status: button::Status) -> button::Style {
    let danger = theme.palette().danger;
    filled(danger.base, danger.strong, status)
}

fn filled(rest: Pair, hovered: Pair, status: button::Status) -> button::Style {
    let pair = match status {
        button::Status::Active | button::Status::Pressed | button::Status::Disabled => rest,
        button::Status::Hovered => hovered,
    };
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

/// A text input, with a red border unless what it holds is `valid`.
pub fn input(valid: bool) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |theme, status| {
        let style = text_input::default(theme, status);
        let palette = theme.palette();
        text_input::Style {
            background: palette.background.weak.color.into(),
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
        let theme = theme();
        let palette = theme.palette();
        let pairs = [
            ("base", palette.background.base),
            ("weakest", palette.background.weakest),
            ("weak", palette.background.weak),
            ("strong", palette.background.strong),
            ("strongest", palette.background.strongest),
            ("primary", palette.primary.base),
            ("primary hovered", palette.primary.strong),
            ("selected", palette.primary.weak),
            ("danger", palette.danger.base),
            ("danger hovered", palette.danger.strong),
        ];
        for (name, pair) in pairs {
            let contrast = pair.color.relative_contrast(pair.text);
            assert!(contrast >= 4.5, "{name}: {contrast}");
        }

        let surface = palette.background.weakest.color;
        for (name, swatch) in [
            ("danger", palette.danger),
            ("warning", palette.warning),
            ("success", palette.success),
        ] {
            let contrast = swatch.base.color.relative_contrast(surface);
            assert!(contrast >= 4.5, "{name} text: {contrast}");
        }
    }
}
