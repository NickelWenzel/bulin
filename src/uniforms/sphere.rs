//! The popover of a vec3: a trackball that picks its direction, and its length.

use iced::widget::{canvas, column, row};
use iced::{Center, Element, Vector};

use super::ROW_HEIGHT;
use super::uniform::{AXES, AXIS_WIDTH, PAD_SIZE, content_width};
use crate::control::{scrub, trackball};
use crate::core::rotation::Rotation;
use crate::core::uniform::{join, split};

#[derive(Debug, Clone)]
pub enum Message {
    /// Sets the components, turning the sphere to their direction.
    Set((f32, f32, f32)),
    /// Rolls the sphere by this drag, in radii with `y` up, keeping the vector's length.
    Turn(Vector),
    /// Turns the vector to this polar angle in degrees from `+z`, keeping its azimuth and length.
    Polar(f32),
    /// Turns the vector to this azimuth in degrees counterclockwise from `+x`, keeping its polar
    /// angle and length.
    Azimuth(f32),
    /// Sets the vector's length, keeping its direction.
    Length(f32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct State {
    /// Takes `+z` to the vector's direction. It is kept so the direction survives a length of 0
    /// and the sphere keeps its twist.
    rotation: Rotation,
}

impl State {
    pub fn new(value: (f32, f32, f32)) -> Self {
        Self {
            rotation: split(value).map_or(Rotation::IDENTITY, |(_, direction)| {
                Rotation::toward(direction, 0.0)
            }),
        }
    }

    /// Applies `message` to the vector `value` and returns the new one, if it changed.
    pub fn update(&mut self, message: Message, value: (f32, f32, f32)) -> Option<(f32, f32, f32)> {
        let length = split(value).map_or(0.0, |(length, _)| length);

        // The value always joins the length to the kept rotation's direction, so neither one is
        // lost when the other changes.
        let (polar, azimuth) = self.rotation.angles();
        let length = match message {
            Message::Set(new) => {
                if new == value {
                    return None;
                }
                self.follow(new);
                return Some(new);
            }
            Message::Turn(drag) => {
                self.rotation = self.rotation.then(trackball::turn(drag));
                length
            }
            Message::Polar(degrees) => {
                self.rotation = Rotation::spherical(degrees.to_radians(), azimuth);
                length
            }
            Message::Azimuth(degrees) => {
                self.rotation = Rotation::spherical(polar, degrees.to_radians());
                length
            }
            Message::Length(new) => new.clamp(0.0, f32::MAX),
        };
        let changed = join(length, self.rotation.apply((0.0, 0.0, 1.0)));
        (changed != value).then_some(changed)
    }

    /// Turns the sphere to the direction of a `value` set elsewhere, without a twist.
    pub fn follow(&mut self, value: (f32, f32, f32)) {
        // A zero vector has no direction to give, so the chosen one stays.
        if let Some((_, direction)) = split(value) {
            self.rotation = Rotation::toward(direction, self.rotation.angles().1);
        }
    }

    /// A trackball, the length and spherical angles, and the components' fields.
    pub fn view(&self, (x, y, z): (f32, f32, f32)) -> Element<'_, Message> {
        let length = split((x, y, z)).map_or(0.0, |(length, _)| length);
        let (polar, azimuth) = self.rotation.angles();
        let sphere = canvas(trackball::trackball(self.rotation, Message::Turn))
            .width(PAD_SIZE)
            .height(PAD_SIZE);
        let spherical = row![
            scrub::scrub(length, Message::Length)
                .label("r")
                .speed(0.01)
                .range(0.0..=f32::MAX)
                .height(ROW_HEIGHT),
            scrub::scrub(polar.to_degrees(), Message::Polar)
                .label("θ")
                .speed(1.0)
                .range(0.0..=180.0)
                .height(ROW_HEIGHT),
            scrub::scrub(azimuth.to_degrees(), Message::Azimuth)
                .label("φ")
                .speed(1.0)
                .height(ROW_HEIGHT),
        ]
        .spacing(2);
        let fields = row((0..3).map(|index| {
            scrub::scrub([x, y, z][index], move |component: f32| {
                let mut components = [x, y, z];
                components[index] = component;
                Message::Set(components.into())
            })
            .label(AXES[index])
            .speed(0.01)
            .height(ROW_HEIGHT)
            .into()
        }))
        .spacing(2);

        column![sphere, spherical, fields]
            .spacing(4)
            .padding(8)
            .width(content_width(3, AXIS_WIDTH) + 16.0)
            .align_x(Center)
            .into()
    }

    #[cfg(test)]
    pub fn rotation(&self) -> Rotation {
        self.rotation
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sphere rolled off its spherical rotation, and the vector it points along.
    fn twisted() -> (State, (f32, f32, f32)) {
        let mut state = State::new((0.0, 0.0, 2.0));
        let mut value = (0.0, 0.0, 2.0);
        for drag in [Vector::new(0.5, 0.0), Vector::new(0.0, 0.5)] {
            value = state.update(Message::Turn(drag), value).unwrap();
        }
        let (_, direction) = split(value).unwrap();
        assert_ne!(
            state.rotation,
            Rotation::toward(direction, state.rotation.angles().1)
        );
        (state, value)
    }

    #[test]
    fn a_new_length_keeps_the_twist() {
        let (mut state, value) = twisted();
        let rotation = state.rotation;

        assert!(state.update(Message::Length(5.0), value).is_some());

        assert_eq!(state.rotation, rotation);
    }

    #[test]
    fn rolling_adds_to_the_twist() {
        let (mut state, value) = twisted();
        let rotation = state.rotation;
        let drag = Vector::new(0.25, -0.5);

        assert!(state.update(Message::Turn(drag), value).is_some());

        assert_eq!(state.rotation, rotation.then(trackball::turn(drag)));
    }

    #[test]
    fn a_component_field_turns_the_sphere_without_a_twist() {
        let (mut state, value) = twisted();
        let azimuth = state.rotation.angles().1;

        // The pole has no azimuth of its own, so it shows the kept one.
        let changed = state.update(Message::Set((0.0, 0.0, 3.0)), value);

        assert_eq!(changed, Some((0.0, 0.0, 3.0)));
        assert_eq!(state.rotation, Rotation::toward((0.0, 0.0, 1.0), azimuth));
    }

    #[test]
    fn a_component_field_keeps_the_rotation_when_the_vector_is_zero_or_unchanged() {
        let (mut state, value) = twisted();
        let rotation = state.rotation;

        assert_eq!(state.update(Message::Set(value), value), None);
        assert_eq!(state.rotation, rotation);

        let zero = state.update(Message::Set((0.0, 0.0, 0.0)), value);
        assert_eq!(zero, Some((0.0, 0.0, 0.0)));
        assert_eq!(state.rotation, rotation);
    }
}
