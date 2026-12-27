//! The popover of a color: an HSV picker, its hex code and its channels.

use std::f32::consts::{FRAC_PI_2, PI};
use std::mem;

use iced::widget::{column, container, row, space, stack, text, text_input};
use iced::{Color, Element, Fill, Point, Theme, gradient};

use super::ROW_HEIGHT;
use super::uniform::{PAD_SIZE, backdrop, content_width};
use crate::control::{pad, scrub};
use crate::core::color;
use crate::core::uniform::Type;

const CHANNELS: [&str; 4] = ["r", "g", "b", "a"];

/// The thickness of the hue and alpha strips, in logical pixels.
const STRIP: f32 = 12.0;

/// The narrowest a channel field gets, so its letter stays clear of its value.
const CHANNEL_WIDTH: f32 = 60.0;

#[derive(Debug, Clone)]
pub enum Message {
    /// Sets the color, taking its hue and saturation.
    Set(Type),
    /// Sets the color's saturation and value to this point's `x` and `y`, keeping its hue.
    Sv(Point),
    /// Sets the color's hue, keeping its saturation and value.
    Hue(f32),
    Alpha(f32),
    HexChanged(String),
    /// Applies the typed hex code when the color can hold it.
    HexSubmitted,
}

/// The hue and saturation are kept for when the color can't tell them, as for black and greys.
#[derive(Debug, Clone, PartialEq)]
pub struct State {
    hue: f32,
    saturation: f32,
    /// The hex code being typed, if any, shown in place of the color's own.
    hex_text: Option<String>,
}

impl State {
    /// A picker for `value`, a `Col3` or `Col4`.
    pub fn new(value: Type) -> Self {
        let hsv = hsv(value);
        Self {
            hue: hsv.hue,
            saturation: hsv.saturation,
            hex_text: None,
        }
    }

    /// Applies `message` to the color `value` and returns the new one, if it changed. The new
    /// one has the variant of `value`, so a `Col3` never gains an alpha.
    pub fn update(&mut self, message: Message, value: Type) -> Option<Type> {
        let changed = match message {
            Message::Set(new) => {
                if new == value || mem::discriminant(&new) != mem::discriminant(&value) {
                    return None;
                }
                self.follow(new);
                Some(new)
            }
            Message::Sv(point) => {
                self.saturation = point.x;
                self.hex_text = None;
                let hsv = color::Hsv {
                    hue: self.hue,
                    saturation: point.x,
                    value: point.y,
                };
                with_color(value, hsv.to_rgb(), None)
            }
            Message::Hue(new) => {
                self.hue = new;
                self.hex_text = None;
                let hsv = color::Hsv {
                    hue: new,
                    saturation: self.saturation,
                    value: hsv(value).value,
                };
                with_color(value, hsv.to_rgb(), None)
            }
            Message::Alpha(alpha) => {
                self.hex_text = None;
                value.with_component(3, alpha.into())
            }
            Message::HexChanged(text) => {
                self.hex_text = Some(text);
                None
            }
            Message::HexSubmitted => {
                let changed = self
                    .hex_text
                    .as_deref()
                    .and_then(color::parse_hex)
                    .and_then(|(rgb, alpha)| with_color(value, rgb, alpha));
                // A refused code stays for the user to correct.
                if let Some(changed) = changed {
                    self.follow(changed);
                }
                changed
            }
        };
        changed.filter(|changed| *changed != value)
    }

    /// Takes the hue and saturation of a `value` set elsewhere, unless it has none to give: black
    /// keeps both, and a grey keeps the hue. The hex code being typed is dropped.
    pub fn follow(&mut self, value: Type) {
        let hsv = hsv(value);
        if hsv.value > 0.0 {
            if hsv.saturation > 0.0 {
                self.hue = hsv.hue;
            }
            self.saturation = hsv.saturation;
        }
        self.hex_text = None;
    }

    /// A saturation-value square and a hue strip, an alpha strip when `value` has an alpha, the
    /// hex code, and the channels' fields.
    pub fn view(&self, value: Type) -> Element<'_, Message> {
        let gradient = |gradient: gradient::Linear| {
            move |_theme: &Theme| container::Style {
                background: Some(gradient.into()),
                ..container::Style::default()
            }
        };
        let pure = |hue: f32| {
            let (r, g, b) = color::Hsv {
                hue,
                saturation: 1.0,
                value: 1.0,
            }
            .to_rgb();
            Color::from_rgb(r, g, b)
        };
        let (components, count) = value.components();
        let [r, g, b, a] = components.map(|component| component as f32);
        let rgb = (r, g, b);
        let alpha = (count == 4).then_some(a);
        let width = content_width(count, CHANNEL_WIDTH);

        // An angle of π/2 runs left to right, and π top to bottom.
        let sv = stack![
            container(space()).width(Fill).height(Fill).style(gradient(
                gradient::Linear::new(FRAC_PI_2)
                    .add_stop(0.0, Color::WHITE)
                    .add_stop(1.0, pure(self.hue))
            )),
            container(space()).width(Fill).height(Fill).style(gradient(
                gradient::Linear::new(PI)
                    .add_stop(0.0, Color::TRANSPARENT)
                    .add_stop(1.0, Color::BLACK)
            )),
            pad::pad(Point::new(self.saturation, hsv(value).value), Message::Sv,),
        ]
        .width(width)
        .height(PAD_SIZE);
        let hues = (0..=6).fold(gradient::Linear::new(FRAC_PI_2), |hues, sixth| {
            let offset = sixth as f32 / 6.0;
            hues.add_stop(offset, pure(offset))
        });
        let hue_strip = stack![
            container(space())
                .width(Fill)
                .height(Fill)
                .style(gradient(hues)),
            pad::pad(Point::new(self.hue, 0.5), |point| Message::Hue(point.x)),
        ]
        .width(width)
        .height(STRIP);
        let alpha_strip = alpha.map(|alpha| {
            stack![
                backdrop(),
                container(space()).width(Fill).height(Fill).style(gradient(
                    gradient::Linear::new(FRAC_PI_2)
                        .add_stop(0.0, Color::from_rgba(r, g, b, 0.0))
                        .add_stop(1.0, Color::from_rgb(r, g, b))
                )),
                pad::pad(Point::new(alpha, 0.5), |point| Message::Alpha(point.x)),
            ]
            .width(width)
            .height(STRIP)
        });

        let hex_text = self.hex_text.as_deref();
        let valid = hex_text.is_none_or(|text| {
            color::parse_hex(text).is_some_and(|(_, typed)| typed.is_none() || alpha.is_some())
        });
        let hex = text_input(
            "",
            hex_text.map_or_else(|| color::hex(rgb, alpha), str::to_owned),
        )
        .on_input(Message::HexChanged)
        .on_submit(Message::HexSubmitted)
        .size(14)
        .line_height(text::LineHeight::Absolute(ROW_HEIGHT.into()))
        .padding([0, 6])
        .style(move |theme: &Theme, status| {
            let style = text_input::default(theme, status);
            if valid {
                style
            } else {
                text_input::Style {
                    border: style.border.color(theme.palette().danger.base.color),
                    ..style
                }
            }
        });

        let fields = row((0..count).map(|index| {
            scrub::scrub(components[index] as f32, move |component: f32| {
                Message::Set(
                    value
                        .with_component(index, component.into())
                        .unwrap_or(value),
                )
            })
            .label(CHANNELS[index])
            .speed(0.005)
            .range(0.0..=1.0)
            .height(ROW_HEIGHT)
            .into()
        }))
        .spacing(2);

        column![sv, hue_strip]
            .push(alpha_strip)
            .push(hex)
            .push(fields)
            .spacing(6)
            .padding(8)
            .width(width + 16.0)
            .into()
    }

    #[cfg(test)]
    pub fn hue(&self) -> f32 {
        self.hue
    }

    #[cfg(test)]
    pub fn hex_text(&self) -> Option<&str> {
        self.hex_text.as_deref()
    }
}

/// The hue, saturation and value of the color `value`.
fn hsv(value: Type) -> color::Hsv {
    let ([r, g, b, _], _) = value.components();
    color::Hsv::from_rgb((r as f32, g as f32, b as f32))
}

/// `value`, a color, with its channels set to `rgb`, and its alpha too when there is one, or
/// `None` when it can't hold them, as a `Col3` can't hold an alpha.
fn with_color(value: Type, (r, g, b): (f32, f32, f32), alpha: Option<f32>) -> Option<Type> {
    let value = value
        .with_component(0, r.into())?
        .with_component(1, g.into())?
        .with_component(2, b.into())?;
    match alpha {
        Some(alpha) => value.with_component(3, alpha.into()),
        None => Some(value),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLUE: Type = Type::Col3((0.0, 0.0, 1.0));

    /// A picker for `value` with the hex code `text` typed into it.
    fn typing(value: Type, text: &str) -> State {
        let mut state = State::new(value);
        assert_eq!(
            state.update(Message::HexChanged(text.to_owned()), value),
            None
        );
        state
    }

    #[test]
    fn black_keeps_the_hue_and_saturation_and_a_grey_the_hue() {
        let mut state = State::new(BLUE);
        let hue = state.hue;

        state.follow(Type::Col3((0.0, 0.0, 0.0)));
        assert_eq!((state.hue, state.saturation), (hue, 1.0));

        state.follow(Type::Col3((0.5, 0.5, 0.5)));
        assert_eq!((state.hue, state.saturation), (hue, 0.0));
    }

    #[test]
    fn a_channel_field_takes_the_hue_and_drops_the_typed_code() {
        let mut state = typing(BLUE, "#12");
        let green = Type::Col3((0.0, 1.0, 0.0));

        assert_eq!(state.update(Message::Set(green), BLUE), Some(green));

        assert_eq!(state, State::new(green));
    }

    #[test]
    fn a_channel_field_that_changes_nothing_keeps_the_typed_code() {
        for refused in [BLUE, Type::Col4((1.0, 0.0, 0.0, 1.0))] {
            let mut state = typing(BLUE, "#12");

            assert_eq!(state.update(Message::Set(refused), BLUE), None);

            assert_eq!(state, typing(BLUE, "#12"));
        }
    }

    #[test]
    fn submitting_the_code_of_the_color_itself_only_drops_the_text() {
        let mut state = typing(BLUE, "#0000ff");

        assert_eq!(state.update(Message::HexSubmitted, BLUE), None);

        assert_eq!(state, State::new(BLUE));
    }

    #[test]
    fn the_square_and_strips_drop_the_typed_code() {
        for message in [
            Message::Sv(Point::new(0.5, 0.5)),
            Message::Hue(0.25),
            Message::Alpha(0.5),
        ] {
            let mut state = typing(BLUE, "#12");
            let _ = state.update(message, BLUE);
            assert_eq!(state.hex_text, None);
        }
    }
}
