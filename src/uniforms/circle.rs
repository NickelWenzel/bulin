//! The popover of a vec2: a circle that picks its angle, and its length.

use iced::widget::{column, container, row, rule, space, stack};
use iced::{Center, Element, Fill, Point, Theme, border};

use super::ROW_HEIGHT;
use super::uniform::{AXES, AXIS_WIDTH, PAD_SIZE, content_width};
use crate::control::{pad, scrub};

#[derive(Debug, Clone)]
pub enum Message {
    /// Sets the components, turning the marker to their angle.
    Set((f32, f32)),
    /// Turns the vector toward this point of the circle, in `[0, 1]²`, keeping its length.
    Toward(Point),
    /// Sets the vector's length, keeping its angle.
    Radius(f32),
    /// Turns the vector to this angle in degrees, counterclockwise from the x axis, keeping its
    /// length.
    Angle(f32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct State {
    /// The marker's angle in radians, kept so it survives a length of 0.
    angle: f32,
}

impl State {
    pub fn new((x, y): (f32, f32)) -> Self {
        let angle = if (x, y) == (0.0, 0.0) {
            0.0
        } else {
            y.atan2(x)
        };
        Self { angle }
    }

    /// Applies `message` to the vector `value` and returns the new one, if it changed.
    pub fn update(&mut self, message: Message, value: (f32, f32)) -> Option<(f32, f32)> {
        let (x, y) = value;

        // The value always joins the length to the kept angle, so neither one is lost when the
        // other changes.
        let radius = match message {
            Message::Set(new) => {
                if new == value {
                    return None;
                }
                self.follow(new);
                return Some(new);
            }
            // The marker stays on the rim, so dragging it only ever turns the value.
            Message::Toward(point) => {
                let (towards_x, towards_y) = (point.x * 2.0 - 1.0, point.y * 2.0 - 1.0);
                if (towards_x, towards_y) != (0.0, 0.0) {
                    self.angle = towards_y.atan2(towards_x);
                }
                x.hypot(y)
            }
            Message::Radius(new) => new.clamp(0.0, f32::MAX),
            Message::Angle(degrees) => {
                self.angle = degrees.to_radians();
                x.hypot(y)
            }
        };
        let changed = (radius * self.angle.cos(), radius * self.angle.sin());
        (changed != value).then_some(changed)
    }

    /// Turns the marker to the angle of a `value` set elsewhere.
    pub fn follow(&mut self, (x, y): (f32, f32)) {
        // A zero vector has no angle to give, so the chosen one stays.
        if (x, y) != (0.0, 0.0) {
            self.angle = y.atan2(x);
        }
    }

    /// A circle over axes with a marker on its rim, the length and angle, and the components'
    /// fields.
    pub fn view(&self, (x, y): (f32, f32)) -> Element<'_, Message> {
        let angle = self.angle;
        let circle = stack![
            container(space())
                .width(Fill)
                .height(Fill)
                .style(|theme: &Theme| container::Style {
                    border: border::rounded(PAD_SIZE / 2.0)
                        .color(theme.palette().background.strong.color)
                        .width(1),
                    ..container::Style::default()
                }),
            container(rule::horizontal(1).style(rule::weak)).center_y(Fill),
            container(rule::vertical(1).style(rule::weak)).center_x(Fill),
            pad::pad(
                Point::new((angle.cos() + 1.0) / 2.0, (angle.sin() + 1.0) / 2.0),
                Message::Toward,
            ),
        ]
        .width(PAD_SIZE)
        .height(PAD_SIZE);
        let fields = row((0..2).map(|index| {
            scrub::scrub([x, y][index], move |component: f32| {
                let mut components = [x, y];
                components[index] = component;
                Message::Set(components.into())
            })
            .label(AXES[index])
            .speed(0.01)
            .height(ROW_HEIGHT)
            .into()
        }))
        .spacing(2);
        let polar = row![
            scrub::scrub(x.hypot(y), Message::Radius)
                .label("r")
                .speed(0.01)
                .range(0.0..=f32::MAX)
                .height(ROW_HEIGHT),
            scrub::scrub(angle.to_degrees(), Message::Angle)
                .label("θ")
                .speed(1.0)
                .height(ROW_HEIGHT),
        ]
        .spacing(2);

        column![circle, polar, fields]
            .spacing(4)
            .padding(8)
            .width(content_width(2, AXIS_WIDTH) + 16.0)
            .align_x(Center)
            .into()
    }

    #[cfg(test)]
    pub fn angle(&self) -> f32 {
        self.angle
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_component_field_turns_the_marker_unless_the_vector_is_zero() {
        let mut state = State::new((1.0, 0.0));

        let up = state.update(Message::Set((0.0, 2.0)), (1.0, 0.0));
        assert_eq!(up, Some((0.0, 2.0)));
        assert_eq!(state.angle, std::f32::consts::FRAC_PI_2);

        let zero = state.update(Message::Set((0.0, 0.0)), (0.0, 2.0));
        assert_eq!(zero, Some((0.0, 0.0)));
        assert_eq!(state.angle, std::f32::consts::FRAC_PI_2);
    }

    #[test]
    fn the_center_of_the_circle_keeps_the_angle() {
        let mut state = State::new((0.0, 1.0));
        let angle = state.angle;

        let _ = state.update(Message::Toward(Point::new(0.5, 0.5)), (0.0, 1.0));

        assert_eq!(state.angle, angle);
    }
}
