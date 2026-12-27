//! The controls for one uniform.

use iced::widget::{button, column, container, row, space, stack, text, text_input};
use iced::{Center, Color, Element, Fill, FillPortion, Theme, border};
use num_traits::AsPrimitive;

use super::editor::{self, Editor};
use super::{ROW_HEIGHT, TYPING_ID, Typing};
use crate::control::{outside, popover, scrub};
use crate::core::color;
use crate::core::uniform::{Type, Uniform};

#[derive(Debug, Clone)]
pub enum Message {
    Set(Type),
    /// Replaces the field of the component at this index with a text input.
    StartTyping(usize),
    /// Opens the value's editor in a popover.
    Open,
    /// A message of the editor in the open popover.
    Editor(editor::Message),
}

pub const AXES: [&str; 4] = ["x", "y", "z", "w"];

/// The side of the square a pad, circle or sphere fills, in logical pixels.
pub const PAD_SIZE: f32 = 160.0;

/// The narrowest a vector component or angle field gets, so its letter stays clear of a value
/// with a sign and a few integer digits.
pub const AXIS_WIDTH: f32 = 80.0;

/// The width of a popover's content holding rows of up to `count` fields at least `field`
/// wide, or `PAD_SIZE` if that is wider.
pub fn content_width(count: usize, field: f32) -> f32 {
    (count as f32 * field + (count - 1) as f32 * 2.0).max(PAD_SIZE)
}

/// A uniform's name and a scrub field for each component of its value, or a text input for
/// the component being typed. A vec2 and a vec3 have a button opening their `editor` next to
/// them, and a color shows a swatch and its hex code that open it.
pub fn view<'a>(
    uniform: &'a Uniform,
    typing: Option<&'a Typing>,
    editor: Option<&'a Editor>,
) -> Element<'a, super::Message> {
    let content = editor
        .and_then(|editor| editor.view(uniform.value))
        .map(|content| {
            content.map(|message| super::Message::Uniform {
                name: uniform.name().to_owned(),
                message: Message::Editor(message),
            })
        });
    let fields = match uniform.value {
        Type::Int(_) | Type::VecInt2(_) | Type::VecInt3(_) | Type::VecInt4(_) => {
            fields::<i32>(uniform, typing, 0.25)
        }
        Type::Float(_) | Type::VecFloat4(_) => fields::<f32>(uniform, typing, 0.01),
        Type::VecFloat2(_) => {
            let anchor = button(text("xy").size(14).center().height(Fill))
                .on_press(super::Message::Uniform {
                    name: uniform.name().to_owned(),
                    message: Message::Open,
                })
                .style(button::text)
                .padding([0, 4])
                .height(ROW_HEIGHT);

            row![
                fields::<f32>(uniform, typing, 0.01),
                popover::popover(anchor, content, super::Message::Close),
            ]
            .spacing(2)
            .width(FillPortion(3))
            .into()
        }
        Type::VecFloat3(_) => {
            let anchor = button(text("→").size(14).center().height(Fill))
                .on_press(super::Message::Uniform {
                    name: uniform.name().to_owned(),
                    message: Message::Open,
                })
                .style(button::text)
                .padding([0, 4])
                .height(ROW_HEIGHT);

            row![
                fields::<f32>(uniform, typing, 0.01),
                popover::popover(anchor, content, super::Message::Close),
            ]
            .spacing(2)
            .width(FillPortion(3))
            .into()
        }
        Type::Col3(_) | Type::Col4(_) => {
            let ([r, g, b, a], count) = uniform.value.components();
            let rgb = (r as f32, g as f32, b as f32);
            let alpha = (count == 4).then_some(a as f32);
            let fill = Color::from_rgba(rgb.0, rgb.1, rgb.2, alpha.unwrap_or(1.0));
            let size = ROW_HEIGHT - 6.0;
            let swatch = container(space())
                .width(size)
                .height(size)
                .style(move |theme: &Theme| container::Style {
                    background: Some(fill.into()),
                    border: border::rounded(2)
                        .color(theme.palette().background.strong.color)
                        .width(1),
                    ..container::Style::default()
                });
            let swatch: Element<'a, super::Message> = if alpha.is_some() {
                stack![backdrop(), swatch].width(size).height(size).into()
            } else {
                swatch.into()
            };
            let anchor = button(
                row![swatch, text(color::hex(rgb, alpha)).size(14)]
                    .spacing(6)
                    .height(Fill)
                    .align_y(Center),
            )
            .on_press(super::Message::Uniform {
                name: uniform.name().to_owned(),
                message: Message::Open,
            })
            .style(button::text)
            .padding([0, 4])
            .width(FillPortion(3))
            .height(ROW_HEIGHT);

            popover::popover(anchor, content, super::Message::Close).into()
        }
    };

    row![text(uniform.name()).width(FillPortion(1)), fields]
        .spacing(4)
        .height(ROW_HEIGHT)
        .align_y(Center)
        .into()
}

/// Two tones, light above dark, for a translucent color to show its alpha against.
pub fn backdrop<'a, Message: 'a>() -> Element<'a, Message> {
    let tone = |tone: Color| {
        container(space())
            .width(Fill)
            .height(Fill)
            .style(move |_theme: &Theme| container::Style {
                background: Some(tone.into()),
                ..container::Style::default()
            })
    };

    column![tone(Color::WHITE), tone(Color::from_rgb(0.4, 0.4, 0.4))].into()
}

/// A scrub field per component of `uniform`'s value, editing it as a `T`, with `typing`'s
/// component as a text input instead. Vectors label each field.
fn fields<'a, T>(
    uniform: &'a Uniform,
    typing: Option<&'a Typing>,
    speed: f64,
) -> Element<'a, super::Message>
where
    T: scrub::Input + 'a,
    f64: AsPrimitive<T>,
{
    let value = uniform.value;
    let (components, count) = value.components();

    row((0..count).map(|index| {
        if let Some(typing) = typing.filter(|typing| typing.component == index) {
            let valid = typing.value(value).is_some();
            let input = text_input("", &typing.text)
                .id(TYPING_ID)
                .on_input(super::Message::TypingChanged)
                .on_submit(super::Message::Submit)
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
            return outside::outside(input, super::Message::Submit).into();
        }

        // The fields keep components the type can hold, so a refusal only keeps the old value.
        let field = scrub::scrub::<T, _>(components[index].as_(), move |component| {
            Message::Set(
                value
                    .with_component(index, component.as_())
                    .unwrap_or(value),
            )
        })
        .on_click(Message::StartTyping(index))
        .speed(speed)
        .height(ROW_HEIGHT);
        let field: Element<'a, Message> = if count > 1 {
            field.label(AXES[index]).into()
        } else {
            field.into()
        };
        field.map(move |message| super::Message::Uniform {
            name: uniform.name().to_owned(),
            message,
        })
    }))
    .spacing(2)
    .width(FillPortion(3))
    .into()
}
