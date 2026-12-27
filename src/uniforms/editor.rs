//! The editor in a uniform's popover, one kind for each type of value that has one.

use iced::Element;

use super::{circle, picker, sphere};
use crate::core::uniform::Type;

/// An open editor, holding what its value can't give back.
#[derive(Debug, Clone, PartialEq)]
pub enum Editor {
    Circle(circle::State),
    Picker(picker::State),
    Sphere(sphere::State),
}

#[derive(Debug, Clone)]
pub enum Message {
    Circle(circle::Message),
    Picker(picker::Message),
    Sphere(sphere::Message),
}

impl Editor {
    /// The editor for `value`, or `None` when its type has none.
    pub fn open(value: Type) -> Option<Self> {
        match value {
            Type::VecFloat2(vector) => Some(Self::Circle(circle::State::new(vector))),
            Type::VecFloat3(vector) => Some(Self::Sphere(sphere::State::new(vector))),
            Type::Col3(_) | Type::Col4(_) => Some(Self::Picker(picker::State::new(value))),
            Type::Int(_)
            | Type::Float(_)
            | Type::VecFloat4(_)
            | Type::VecInt2(_)
            | Type::VecInt3(_)
            | Type::VecInt4(_) => None,
        }
    }

    /// Applies `message` to `value` and returns the new one, if it changed. A message or a value
    /// of another editor changes nothing.
    pub fn update(&mut self, message: Message, value: Type) -> Option<Type> {
        match message {
            Message::Circle(message) => {
                let (Self::Circle(circle), Type::VecFloat2(vector)) = (self, value) else {
                    return None;
                };
                circle.update(message, vector).map(Type::VecFloat2)
            }
            Message::Picker(message) => {
                let (Self::Picker(picker), Type::Col3(_) | Type::Col4(_)) = (self, value) else {
                    return None;
                };
                picker.update(message, value)
            }
            Message::Sphere(message) => {
                let (Self::Sphere(sphere), Type::VecFloat3(vector)) = (self, value) else {
                    return None;
                };
                sphere.update(message, vector).map(Type::VecFloat3)
            }
        }
    }

    /// Follows a `value` set elsewhere. A change returned by [`update`](Self::update) is the
    /// editor's own and needs no following, which would lose what the value can't give back.
    pub fn follow(&mut self, value: Type) {
        match self {
            Self::Circle(circle) => {
                if let Type::VecFloat2(vector) = value {
                    circle.follow(vector);
                }
            }
            Self::Picker(picker) => {
                if let Type::Col3(_) | Type::Col4(_) = value {
                    picker.follow(value);
                }
            }
            Self::Sphere(sphere) => {
                if let Type::VecFloat3(vector) = value {
                    sphere.follow(vector);
                }
            }
        }
    }

    /// The popover's content for `value`, or `None` when its type has another editor or none.
    pub fn view(&self, value: Type) -> Option<Element<'_, Message>> {
        match self {
            Self::Circle(circle) => {
                let Type::VecFloat2(vector) = value else {
                    return None;
                };
                Some(circle.view(vector).map(Message::Circle))
            }
            Self::Picker(picker) => {
                let (Type::Col3(_) | Type::Col4(_)) = value else {
                    return None;
                };
                Some(picker.view(value).map(Message::Picker))
            }
            Self::Sphere(sphere) => {
                let Type::VecFloat3(vector) = value else {
                    return None;
                };
                Some(sphere.view(vector).map(Message::Sphere))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_or_value_of_another_editor_changes_nothing() {
        let vector = Type::VecFloat2((1.0, 0.0));
        let color = Type::Col3((0.0, 0.0, 1.0));
        let mut editor = Editor::open(vector).unwrap();

        let foreign = Message::Picker(picker::Message::Hue(0.5));
        assert_eq!(editor.update(foreign, vector), None);
        let own = Message::Circle(circle::Message::Angle(90.0));
        assert_eq!(editor.update(own, color), None);
        editor.follow(color);

        assert_eq!(Some(editor), Editor::open(vector));
    }
}
