//! The uniforms editor: the user's uniforms and the clock behind `time`.

pub mod candidate;
mod circle;
mod clock;
mod editor;
mod picker;
mod sphere;
mod uniform;

use iced::keyboard::{self, key};
use iced::widget::{self, button, column, container, operation, row, scrollable, text};
use iced::{Center, Element, Fill, Subscription, Task};

use crate::action::Action;
use crate::control::icon::{self, icon};
use crate::control::reveal::reveal_part;
use crate::core::uniform::Type;
use crate::core::{Clock, Uniforms};
use crate::theme;

use editor::Editor;

/// The height of a uniform's row and its controls.
const ROW_HEIGHT: f32 = theme::CONTROL;

/// The text input of the component being typed. Only one exists at a time.
const TYPING_ID: widget::Id = widget::Id::new("typing");

/// The container of that input, and the list it is scrolled into view in.
const FIELD_ID: widget::Id = widget::Id::new("typing field");
const LIST_ID: widget::Id = widget::Id::new("uniforms");

#[derive(Debug, Clone)]
pub enum Message {
    Clock(clock::Message),
    Uniform {
        name: String,
        message: uniform::Message,
    },
    TypingChanged(String),
    /// Applies the typed text when the component can hold it.
    Submit,
    /// Tab was pressed while a component is typed.
    Tabbed {
        is_back: bool,
    },
    /// Applies the typed text and goes on to the next field, or to the one before.
    Step {
        is_back: bool,
    },
    CancelTyping,
    /// Closes the open popover.
    Close,
    /// The user asked to add a uniform.
    New,
    Remove(String),
    RemoveTime,
}

pub enum Instruction {
    /// The user moved a slider or paused, started or reset the clock; the layout is the same.
    Edited,
    /// Time passed on the running clock; nothing else changed.
    Ticked,
    /// Uniforms or time were added or removed.
    Layout,
    /// Ask for a new uniform.
    New,
}

pub struct State {
    uniforms: Uniforms,
    clock: Option<clock::State>,
    typing: Option<Typing>,
    /// The uniform whose popover is open, and its editor's state. Only one is open at a time.
    editor: Option<(String, Editor)>,
}

/// A component whose value is being typed as text.
pub struct Typing {
    name: String,
    component: usize,
    text: String,
}

impl State {
    pub fn new(uniforms: Uniforms, clock: Option<Clock>) -> Self {
        Self {
            uniforms,
            clock: clock.map(clock::State::from),
            typing: None,
            editor: None,
        }
    }

    pub fn update(&mut self, message: Message) -> Action<Instruction, Message> {
        match message {
            Message::Clock(message) => match self.clock.as_mut() {
                Some(clock) => Action::instruction(match clock.update(message) {
                    clock::Instruction::Edited => Instruction::Edited,
                    clock::Instruction::Ticked => Instruction::Ticked,
                }),
                None => Action::none(),
            },
            Message::Uniform {
                name,
                message: uniform::Message::Set(value),
            } => {
                self.typing = None;
                if !self.uniforms.set(&name, value) {
                    return Action::none();
                }
                if let Some((_, editor)) = self.editor.as_mut().filter(|(open, _)| *open == name) {
                    editor.follow(value);
                }
                Action::instruction(Instruction::Edited)
            }
            Message::Uniform {
                name,
                message: uniform::Message::StartTyping(component),
            } => Action::task(self.type_into(name, component)),
            Message::Uniform {
                name,
                message: uniform::Message::Open,
            } => {
                self.typing = None;
                let Some(uniform) = self.uniforms.iter().find(|uniform| uniform.name() == name)
                else {
                    return Action::none();
                };
                if let Some(editor) = Editor::open(uniform.value) {
                    self.editor = Some((name, editor));
                }
                Action::none()
            }
            Message::Uniform {
                name,
                message: uniform::Message::Editor(message),
            } => {
                self.typing = None;
                let Some((_, editor)) = self.editor.as_mut().filter(|(open, _)| *open == name)
                else {
                    return Action::none();
                };
                let Some(uniform) = self.uniforms.iter().find(|uniform| uniform.name() == name)
                else {
                    return Action::none();
                };
                match editor.update(message, uniform.value) {
                    Some(changed) if self.uniforms.set(&name, changed) => {
                        Action::instruction(Instruction::Edited)
                    }
                    Some(_) | None => Action::none(),
                }
            }
            Message::TypingChanged(text) => {
                if let Some(typing) = &mut self.typing {
                    typing.text = text;
                }
                Action::none()
            }
            Message::Submit => Action {
                instruction: self.submit(),
                task: Task::none(),
            },
            // The field may have lost the focus, and what has it then takes the key.
            Message::Tabbed { is_back } => {
                Action::task(operation::is_focused(TYPING_ID).then(move |is_focused| {
                    if is_focused {
                        Task::done(Message::Step { is_back })
                    } else {
                        Task::none()
                    }
                }))
            }
            Message::Step { is_back } => {
                let Some(typing) = &self.typing else {
                    return Action::none();
                };
                let from = (typing.name.clone(), typing.component);
                let instruction = self.submit();
                // A refused text stays for the user to correct.
                if self.typing.is_some() {
                    return Action::none();
                }
                // Colors have no number fields.
                let fields: Vec<_> = self
                    .uniforms
                    .iter()
                    .filter(|uniform| !matches!(uniform.value, Type::Col3(_) | Type::Col4(_)))
                    .flat_map(|uniform| {
                        let (_, count) = uniform.value.components();
                        (0..count).map(|component| (uniform.name().to_owned(), component))
                    })
                    .collect();
                let Some(place) = fields.iter().position(|field| *field == from) else {
                    return Action {
                        instruction,
                        task: Task::none(),
                    };
                };
                let step = if is_back { fields.len() - 1 } else { 1 };
                let (name, component) = fields[(place + step) % fields.len()].clone();
                Action {
                    instruction,
                    task: self.type_into(name, component),
                }
            }
            Message::CancelTyping => {
                self.typing = None;
                Action::none()
            }
            Message::Close => {
                self.typing = None;
                self.editor = None;
                Action::none()
            }
            Message::New => {
                self.typing = None;
                Action::instruction(Instruction::New)
            }
            Message::Remove(name) => {
                self.typing = None;
                if self.editor.as_ref().is_some_and(|(open, _)| *open == name) {
                    self.editor = None;
                }
                if self.uniforms.remove(&name) {
                    Action::instruction(Instruction::Layout)
                } else {
                    Action::none()
                }
            }
            Message::RemoveTime => {
                self.typing = None;
                self.clock = None;
                Action::instruction(Instruction::Layout)
            }
        }
    }

    /// Replaces the field of `component` of the uniform `name` with a focused text input.
    fn type_into(&mut self, name: String, component: usize) -> Task<Message> {
        let Some(uniform) = self.uniforms.iter().find(|uniform| uniform.name() == name) else {
            return Task::none();
        };
        // The fields show rounded values, so the text starts from the stored one.
        let value = uniform.value.components().0[component];
        let text = match uniform.value {
            Type::Int(_) | Type::VecInt2(_) | Type::VecInt3(_) | Type::VecInt4(_) => {
                value.to_string()
            }
            _ => (value as f32).to_string(),
        };
        self.typing = Some(Typing {
            name,
            component,
            text,
        });
        Task::batch([
            operation::focus(TYPING_ID),
            operation::select_all(TYPING_ID),
            reveal_part(LIST_ID, FIELD_ID),
        ])
    }

    /// Applies the typed text and stops typing, unless the component can't hold it.
    fn submit(&mut self) -> Option<Instruction> {
        let typing = self.typing.take()?;
        let uniform = self
            .uniforms
            .iter()
            .find(|uniform| uniform.name() == typing.name)?;
        let Some(value) = typing.value(uniform.value) else {
            self.typing = Some(typing);
            return None;
        };
        self.uniforms
            .set(&typing.name, value)
            .then_some(Instruction::Edited)
    }

    /// Adds a uniform named `name`, unless the name can't be one or is taken.
    pub fn add(&mut self, name: &str, value: Type) -> Action<Instruction, Message> {
        self.typing = None;
        match self.uniforms.add(name, value) {
            Ok(()) => Action::instruction(Instruction::Layout),
            Err(error) => {
                tracing::debug!("uniform not added: {error}");
                Action::none()
            }
        }
    }

    /// Adds `time`, unless it is there.
    pub fn add_time(&mut self) -> Action<Instruction, Message> {
        if self.clock.is_some() {
            return Action::none();
        }
        self.typing = None;
        self.clock = Some(clock::State::new());
        Action::instruction(Instruction::Layout)
    }

    pub fn view(&self) -> Element<'_, Message> {
        let time = self.clock.as_ref().map(|clock| {
            row![
                container(clock.view().map(Message::Clock)).width(Fill),
                icon::button(icon::CLOSE, "Remove time", Some(Message::RemoveTime)),
            ]
            .spacing(4)
        });

        let add = button(
            row![icon(icon::ADD), text("Add uniform")]
                .spacing(4)
                .align_y(Center),
        )
        .padding([3, 8])
        .style(theme::flat)
        .on_press(Message::New);

        let uniforms = self.uniforms.iter().map(|value| {
            let typing = self
                .typing
                .as_ref()
                .filter(|typing| typing.name == value.name());
            let editor = self
                .editor
                .as_ref()
                .filter(|(name, _)| name == value.name())
                .map(|(_, editor)| editor);
            row![
                uniform::view(value, typing, editor),
                icon::button(
                    icon::CLOSE,
                    "Remove",
                    Some(Message::Remove(value.name().to_owned()))
                ),
            ]
            .spacing(4)
            .into()
        });
        let hint = (self.clock.is_none() && self.uniforms.iter().next().is_none()).then(|| {
            text(
                "Uniforms are values you adjust while the shader runs. Add one called radius, \
                 and the shader reads it as customs.radius after \
                 import uniforms::customs;",
            )
            .size(theme::SMALL)
            .style(theme::muted)
        });

        scrollable(
            column![add, hint, time]
                .extend(uniforms)
                .spacing(4)
                .padding(8),
        )
        .id(LIST_ID)
        .spacing(0)
        .height(Fill)
        .into()
    }

    /// Pauses or starts the clock, when `time` is on.
    pub fn toggle_time(&mut self) -> Action<Instruction, Message> {
        match &mut self.clock {
            Some(clock) => {
                clock.toggle();
                Action::instruction(Instruction::Edited)
            }
            None => Action::none(),
        }
    }

    /// Sets the clock back to zero, when `time` is on.
    pub fn reset_time(&mut self) -> Action<Instruction, Message> {
        match &mut self.clock {
            Some(clock) => {
                clock.reset();
                Action::instruction(Instruction::Edited)
            }
            None => Action::none(),
        }
    }

    pub fn uniforms(&self) -> &Uniforms {
        &self.uniforms
    }

    /// The clock behind `time`, when it is on.
    pub fn clock(&self) -> Option<Clock> {
        self.clock.as_ref().map(clock::State::clock)
    }

    /// Seconds on the clock, when `time` is on.
    pub fn time(&self) -> Option<f32> {
        self.clock.as_ref().map(clock::State::seconds)
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let clock = if let Some(clock) = &self.clock {
            clock.subscription().map(Message::Clock)
        } else {
            Subscription::none()
        };
        // The text input captures neither Escape nor Tab, so they reach this listener.
        let keys = if self.typing.is_some() {
            keyboard::listen().filter_map(|event| match event {
                keyboard::Event::KeyPressed {
                    key: keyboard::Key::Named(key::Named::Escape),
                    ..
                } => Some(Message::CancelTyping),
                keyboard::Event::KeyPressed {
                    key: keyboard::Key::Named(key::Named::Tab),
                    modifiers,
                    ..
                } => Some(Message::Tabbed {
                    is_back: modifiers.shift(),
                }),
                _ => None,
            })
        } else {
            Subscription::none()
        };

        Subscription::batch([clock, keys])
    }
}

impl Typing {
    /// `value` with the typed component set to the text, or `None` when the text isn't a number
    /// the component can hold.
    fn value(&self, value: Type) -> Option<Type> {
        let component = self.text.trim().parse().ok()?;
        value.with_component(self.component, component)
    }
}

/// Messages the App's tests send, since the modules they come from are private.
#[cfg(test)]
impl Message {
    /// Sets the uniform `name` to `value`, as its controls do.
    pub fn set(name: &str, value: Type) -> Self {
        Message::Uniform {
            name: name.to_owned(),
            message: uniform::Message::Set(value),
        }
    }

    /// Pauses or starts the clock, as its button does.
    pub fn toggle_clock() -> Self {
        Message::Clock(clock::Message::Toggle)
    }

    /// Sets the clock back to zero, as its button does.
    pub fn reset_clock() -> Self {
        Message::Clock(clock::Message::Reset)
    }

    /// Lets the running clock follow time to `now`.
    pub fn tick(now: iced::time::Instant) -> Self {
        Message::Clock(clock::Message::Tick(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::rotation::Rotation;

    fn set(name: &str, value: Type) -> Message {
        Message::Uniform {
            name: name.to_owned(),
            message: uniform::Message::Set(value),
        }
    }

    /// A state with one uniform, `name`, typing `text` into its component `component`.
    fn typing(name: &str, value: Type, component: usize, text: &str) -> State {
        let mut uniforms = Uniforms::default();
        uniforms.add(name, value).unwrap();
        let mut state = State::new(uniforms, None);
        let _ = state.update(Message::Uniform {
            name: name.to_owned(),
            message: uniform::Message::StartTyping(component),
        });
        let _ = state.update(Message::TypingChanged(text.to_owned()));
        state
    }

    fn value(state: &State) -> Type {
        state.uniforms().iter().next().unwrap().value
    }

    #[test]
    fn adding_a_uniform_changes_the_layout_unless_its_name_is_taken() {
        let mut state = State::new(Uniforms::default(), None);

        let added = state.add("radius", Type::Float(0.0)).instruction;
        assert!(matches!(added, Some(Instruction::Layout)));
        let again = state.add("radius", Type::Int(0)).instruction;
        assert!(again.is_none());

        assert_eq!(value(&state), Type::Float(0.0));
        assert_eq!(state.uniforms().iter().count(), 1);
    }

    #[test]
    fn removing_an_unknown_uniform_changes_nothing() {
        let mut state = State::new(Uniforms::default(), None);

        assert!(
            state
                .update(Message::Remove("radius".to_owned()))
                .instruction
                .is_none()
        );
    }

    #[test]
    fn tab_goes_through_the_number_fields_and_applies_them() {
        let mut uniforms = Uniforms::default();
        uniforms.add("offset", Type::VecFloat2((0.0, 0.0))).unwrap();
        uniforms.add("tint", Type::Col3((0.0, 0.0, 0.0))).unwrap();
        uniforms.add("count", Type::Int(3)).unwrap();
        let mut state = State::new(uniforms, None);
        let _ = state.type_into("offset".to_owned(), 0);
        let _ = state.update(Message::TypingChanged("1.5".to_owned()));

        let mut step = |is_back| {
            let action = state.update(Message::Step { is_back });
            let typing = state.typing.as_ref().unwrap();
            let place = (typing.name.clone(), typing.component, typing.text.clone());
            (place, action.instruction.is_some())
        };
        let field =
            |name: &str, component, text: &str| (name.to_owned(), component, text.to_owned());

        assert_eq!(step(false), (field("offset", 1, "0"), true));
        assert_eq!(step(false).0, field("count", 0, "3"));
        assert_eq!(step(false).0, field("offset", 0, "1.5"), "it goes around");
        assert_eq!(step(true).0, field("count", 0, "3"));

        let _ = state.update(Message::TypingChanged("many".to_owned()));
        let _ = state.update(Message::Step { is_back: false });
        assert_eq!(state.typing.unwrap().text, "many", "it is refused");
    }

    #[test]
    fn setting_a_value_is_an_edit() {
        let mut uniforms = Uniforms::default();
        uniforms.add("radius", Type::Float(0.5)).unwrap();
        let mut state = State::new(uniforms, None);

        let instruction = state.update(set("radius", Type::Float(0.7))).instruction;

        assert!(matches!(instruction, Some(Instruction::Edited)));
        let radius = state.uniforms().iter().next().unwrap();
        assert_eq!(radius.value, Type::Float(0.7));
    }

    #[test]
    fn clock_ticks_are_ticks_and_toggles_are_edits() {
        let mut state = State::new(Uniforms::default(), Some(Clock::started()));
        let now = iced::time::Instant::now();

        for message in [clock::Message::Tick(now), clock::Message::Tick(now)] {
            assert!(matches!(
                state.update(Message::Clock(message)).instruction,
                Some(Instruction::Ticked)
            ));
        }
        for message in [clock::Message::Toggle, clock::Message::Reset] {
            assert!(matches!(
                state.update(Message::Clock(message)).instruction,
                Some(Instruction::Edited)
            ));
        }
    }

    #[test]
    fn turning_time_on_and_off_changes_the_layout() {
        let mut state = State::new(Uniforms::default(), None);

        assert!(matches!(
            state.add_time().instruction,
            Some(Instruction::Layout)
        ));
        assert_eq!(state.time(), Some(0.0));
        assert!(state.add_time().instruction.is_none(), "it is there");
        assert!(matches!(
            state.update(Message::RemoveTime).instruction,
            Some(Instruction::Layout)
        ));
        assert_eq!(state.time(), None);
    }

    #[test]
    fn a_click_starts_typing_with_the_full_value() {
        let mut uniforms = Uniforms::default();
        uniforms
            .add("offset", Type::VecFloat2((0.5, 0.123_456)))
            .unwrap();
        let mut state = State::new(uniforms, None);

        let _ = state.update(Message::Uniform {
            name: "offset".to_owned(),
            message: uniform::Message::StartTyping(1),
        });

        let typing = state.typing.as_ref().unwrap();
        assert_eq!(typing.name, "offset");
        assert_eq!(typing.component, 1);
        assert_eq!(typing.text, "0.123456");
    }

    #[test]
    fn submitting_a_different_value_sets_it_and_ends_typing() {
        let mut state = typing("offset", Type::VecFloat2((0.5, 0.5)), 1, " -2.25 ");

        let instruction = state.update(Message::Submit).instruction;

        assert!(matches!(instruction, Some(Instruction::Edited)));
        assert_eq!(value(&state), Type::VecFloat2((0.5, -2.25)));
        assert!(state.typing.is_none());
    }

    #[test]
    fn submitting_the_same_value_ends_typing_without_an_instruction() {
        let mut state = typing("count", Type::Int(3), 0, "3");

        assert!(state.update(Message::Submit).instruction.is_none());
        assert!(state.typing.is_none());
    }

    #[test]
    fn a_refused_submit_keeps_typing_and_changes_nothing() {
        let cases = [
            (Type::Float(0.5), "abc"),
            (Type::Float(0.5), "inf"),
            (Type::Float(0.5), "NaN"),
            (Type::Float(0.5), "1e40"),
            (Type::Int(3), "2.5"),
            (Type::Int(3), "3000000000"),
            (Type::Col3((0.5, 0.5, 0.5)), "1.5"),
        ];

        for (start, text) in cases {
            let mut state = typing("u", start, 0, text);

            assert!(state.update(Message::Submit).instruction.is_none());
            assert_eq!(value(&state), start, "{text}");
            assert_eq!(state.typing.as_ref().unwrap().text, text);
        }
    }

    #[test]
    fn escape_cancels_typing() {
        let mut state = typing("radius", Type::Float(0.5), 0, "2");

        assert!(state.update(Message::CancelTyping).instruction.is_none());
        assert!(state.typing.is_none());
        assert_eq!(value(&state), Type::Float(0.5));
    }

    #[test]
    fn removing_the_typed_uniform_clears_typing() {
        let mut state = typing("radius", Type::Float(0.5), 0, "2");

        let _ = state.update(Message::Remove("radius".to_owned()));

        assert!(state.typing.is_none());
    }

    fn uniform(name: &str, message: uniform::Message) -> Message {
        Message::Uniform {
            name: name.to_owned(),
            message,
        }
    }

    /// A message of the circle open for `offset`.
    fn circle(message: circle::Message) -> Message {
        uniform(
            "offset",
            uniform::Message::Editor(editor::Message::Circle(message)),
        )
    }

    /// A message of the color picker open for `tint`.
    fn picker(message: picker::Message) -> Message {
        uniform(
            "tint",
            uniform::Message::Editor(editor::Message::Picker(message)),
        )
    }

    /// A message of the sphere open for `normal`.
    fn sphere(message: sphere::Message) -> Message {
        uniform(
            "normal",
            uniform::Message::Editor(editor::Message::Sphere(message)),
        )
    }

    /// A state with the uniforms `names`, each the vec2 `value`.
    fn vec2s(names: &[&str], value: (f32, f32)) -> State {
        let mut uniforms = Uniforms::default();
        for name in names {
            uniforms.add(name, Type::VecFloat2(value)).unwrap();
        }
        State::new(uniforms, None)
    }

    #[test]
    fn opening_and_closing_a_vec2_shows_and_hides_its_circle() {
        let mut state = vec2s(&["offset"], (0.5, 0.5));

        let _ = state.update(uniform("offset", uniform::Message::Open));
        let Some((open, Editor::Circle(circle))) = &state.editor else {
            panic!("no circle is open");
        };
        assert_eq!(open, "offset");
        assert_eq!(circle.angle(), std::f32::consts::FRAC_PI_4);

        let _ = state.update(Message::Close);
        assert!(state.editor.is_none());
    }

    #[test]
    fn opening_another_uniform_replaces_the_open_one() {
        let mut state = vec2s(&["offset", "center"], (0.5, 0.5));

        let _ = state.update(uniform("offset", uniform::Message::Open));
        let _ = state.update(uniform("center", uniform::Message::Open));

        assert_eq!(state.editor.unwrap().0, "center");
    }

    #[test]
    fn removing_the_open_uniform_closes_it() {
        let mut state = vec2s(&["offset", "center"], (0.5, 0.5));
        let _ = state.update(uniform("offset", uniform::Message::Open));

        let _ = state.update(Message::Remove("center".to_owned()));
        assert!(state.editor.is_some());

        let _ = state.update(Message::Remove("offset".to_owned()));
        assert!(state.editor.is_none());
    }

    #[test]
    fn dragging_the_circle_turns_a_vec2_keeping_its_length() {
        let mut state = vec2s(&["offset"], (7.0, 0.0));
        let _ = state.update(uniform("offset", uniform::Message::Open));

        let instruction = state
            .update(circle(circle::Message::Toward(iced::Point::new(0.5, 0.1))))
            .instruction;

        assert!(matches!(instruction, Some(Instruction::Edited)));
        let Type::VecFloat2((x, y)) = value(&state) else {
            panic!("not a vec2");
        };
        assert!(x.abs() < 1e-5 && (y + 7.0).abs() < 1e-5, "{x}, {y}");
    }

    #[test]
    fn the_angle_turns_a_vec2_keeping_its_length() {
        let mut state = vec2s(&["offset"], (2.0, 0.0));
        let _ = state.update(uniform("offset", uniform::Message::Open));

        let _ = state.update(circle(circle::Message::Angle(90.0)));

        let Type::VecFloat2((x, y)) = value(&state) else {
            panic!("not a vec2");
        };
        assert!(x.abs() < 1e-6 && (y - 2.0).abs() < 1e-6, "{x}, {y}");
    }

    #[test]
    fn a_vec2_keeps_its_angle_through_a_length_of_0() {
        let mut state = vec2s(&["offset"], (0.0, 3.0));
        let _ = state.update(uniform("offset", uniform::Message::Open));

        let _ = state.update(circle(circle::Message::Radius(0.0)));
        assert_eq!(value(&state), Type::VecFloat2((0.0, 0.0)));
        let _ = state.update(circle(circle::Message::Radius(2.0)));

        let Type::VecFloat2((x, y)) = value(&state) else {
            panic!("not a vec2");
        };
        assert!(x.abs() < 1e-6 && (y - 2.0).abs() < 1e-6, "{x}, {y}");
    }

    /// A state with the color `value` named `tint` and its picker open.
    fn picking(value: Type) -> State {
        let mut uniforms = Uniforms::default();
        uniforms.add("tint", value).unwrap();
        let mut state = State::new(uniforms, None);
        let _ = state.update(uniform("tint", uniform::Message::Open));
        state
    }

    fn open_picker(state: &State) -> &picker::State {
        let Some((_, Editor::Picker(picker))) = &state.editor else {
            panic!("no color picker is open");
        };
        picker
    }

    fn hue(state: &State) -> f32 {
        open_picker(state).hue()
    }

    #[test]
    fn opening_a_color_stores_its_hue() {
        let state = picking(Type::Col3((0.0, 0.0, 1.0)));

        assert!((hue(&state) - 2.0 / 3.0).abs() < 1e-6);
    }

    #[test]
    fn dragging_to_black_keeps_the_hue() {
        let mut state = picking(Type::Col3((0.0, 0.0, 1.0)));
        let blue = hue(&state);

        let _ = state.update(picker(picker::Message::Sv(iced::Point::new(1.0, 0.0))));
        assert_eq!(value(&state), Type::Col3((0.0, 0.0, 0.0)));
        assert_eq!(hue(&state), blue);

        let _ = state.update(picker(picker::Message::Sv(iced::Point::new(1.0, 1.0))));
        assert_eq!(value(&state), Type::Col3((0.0, 0.0, 1.0)));
    }

    #[test]
    fn setting_a_grey_keeps_the_hue() {
        let mut state = picking(Type::Col3((0.0, 0.0, 1.0)));
        let blue = hue(&state);

        let _ = state.update(set("tint", Type::Col3((0.5, 0.5, 0.5))));

        assert_eq!(hue(&state), blue);
    }

    #[test]
    fn submitting_a_hex_code_sets_the_color() {
        let mut state = picking(Type::Col4((0.0, 0.0, 0.0, 0.25)));

        let _ = state.update(picker(picker::Message::HexChanged("#ff0000".to_owned())));
        let instruction = state
            .update(picker(picker::Message::HexSubmitted))
            .instruction;

        assert!(matches!(instruction, Some(Instruction::Edited)));
        assert_eq!(value(&state), Type::Col4((1.0, 0.0, 0.0, 0.25)));
        assert_eq!(open_picker(&state).hex_text(), None);
    }

    #[test]
    fn a_refused_hex_code_changes_nothing() {
        for (start, code) in [
            (Type::Col3((0.5, 0.5, 0.5)), "#12345"),
            (Type::Col3((0.5, 0.5, 0.5)), "#ff000080"),
            (Type::Col4((0.5, 0.5, 0.5, 0.5)), "red"),
        ] {
            let mut state = picking(start);
            let _ = state.update(picker(picker::Message::HexChanged(code.to_owned())));

            let instruction = state
                .update(picker(picker::Message::HexSubmitted))
                .instruction;

            assert!(instruction.is_none(), "{code}");
            assert_eq!(value(&state), start, "{code}");
            assert_eq!(open_picker(&state).hex_text(), Some(code));
        }
    }

    #[test]
    fn a_col3_stays_a_col3_through_every_message() {
        let mut state = picking(Type::Col3((0.2, 0.4, 0.6)));

        for message in [
            picker(picker::Message::Sv(iced::Point::new(0.5, 0.5))),
            picker(picker::Message::Hue(0.25)),
            picker(picker::Message::Alpha(0.5)),
            picker(picker::Message::HexChanged("#ff000080".to_owned())),
            picker(picker::Message::HexSubmitted),
            picker(picker::Message::HexChanged("#00ff00".to_owned())),
            picker(picker::Message::HexSubmitted),
            set("tint", Type::Col3((0.1, 0.2, 0.3))),
        ] {
            let _ = state.update(message);

            assert!(matches!(value(&state), Type::Col3(_)));
        }
        assert_eq!(value(&state), Type::Col3((0.1, 0.2, 0.3)));
    }

    /// A state with the vec3 `value` named `normal` and its direction editor open.
    fn pointing(value: (f32, f32, f32)) -> State {
        let mut uniforms = Uniforms::default();
        uniforms.add("normal", Type::VecFloat3(value)).unwrap();
        let mut state = State::new(uniforms, None);
        let _ = state.update(uniform("normal", uniform::Message::Open));
        state
    }

    fn open_sphere(state: &State) -> &sphere::State {
        let Some((_, Editor::Sphere(sphere))) = &state.editor else {
            panic!("no sphere is open");
        };
        sphere
    }

    fn assert_near(state: &State, expected: (f32, f32, f32)) {
        let Type::VecFloat3((x, y, z)) = value(state) else {
            panic!("not a vec3");
        };
        let (ex, ey, ez) = expected;
        assert!(
            (x - ex).abs() < 1e-5 && (y - ey).abs() < 1e-5 && (z - ez).abs() < 1e-5,
            "{:?} is not {expected:?}",
            (x, y, z)
        );
    }

    #[test]
    fn opening_a_zero_vec3_points_it_to_the_front() {
        let state = pointing((0.0, 0.0, 0.0));

        assert_eq!(open_sphere(&state).rotation(), Rotation::IDENTITY);
    }

    #[test]
    fn turning_the_sphere_keeps_the_length() {
        let mut state = pointing((0.0, 0.0, 2.0));

        let instruction = state
            .update(sphere(sphere::Message::Turn(iced::Vector::new(
                std::f32::consts::FRAC_PI_2,
                0.0,
            ))))
            .instruction;

        assert!(matches!(instruction, Some(Instruction::Edited)));
        assert_near(&state, (2.0, 0.0, 0.0));
    }

    #[test]
    fn a_zero_length_keeps_the_chosen_direction() {
        let mut state = pointing((0.0, 0.0, 2.0));

        let _ = state.update(sphere(sphere::Message::Length(0.0)));
        assert_eq!(value(&state), Type::VecFloat3((0.0, 0.0, 0.0)));
        let _ = state.update(sphere(sphere::Message::Polar(90.0)));
        let _ = state.update(sphere(sphere::Message::Azimuth(90.0)));
        let _ = state.update(sphere(sphere::Message::Length(2.0)));

        assert_near(&state, (0.0, 2.0, 0.0));
    }

    #[test]
    fn the_azimuth_survives_a_pole() {
        let mut state = pointing((1.0, 1.0, 0.0));

        let _ = state.update(sphere(sphere::Message::Polar(0.0)));
        let _ = state.update(sphere(sphere::Message::Polar(90.0)));

        let length = 2.0_f32.sqrt();
        assert_near(
            &state,
            (length / 2.0_f32.sqrt(), length / 2.0_f32.sqrt(), 0.0),
        );
    }

    #[test]
    fn setting_a_vec3_follows_its_direction_unless_it_is_zero() {
        let mut state = pointing((0.0, 0.0, 1.0));

        let _ = state.update(set("normal", Type::VecFloat3((0.0, -2.0, 0.0))));
        let _ = state.update(set("normal", Type::VecFloat3((0.0, 0.0, 0.0))));

        let (x, y, z) = open_sphere(&state).rotation().apply((0.0, 0.0, 1.0));
        assert!(x.abs() < 1e-5 && (y + 1.0).abs() < 1e-5 && z.abs() < 1e-5);
    }

    #[test]
    fn setting_a_vec2_follows_its_angle_unless_it_is_zero() {
        let mut state = vec2s(&["offset"], (1.0, 0.0));
        let _ = state.update(uniform("offset", uniform::Message::Open));

        let _ = state.update(set("offset", Type::VecFloat2((0.0, 2.0))));
        let _ = state.update(set("offset", Type::VecFloat2((0.0, 0.0))));

        let Some((_, Editor::Circle(circle))) = &state.editor else {
            panic!("no circle is open");
        };
        assert_eq!(circle.angle(), std::f32::consts::FRAC_PI_2);
    }

    #[test]
    fn setting_a_vec3_drops_the_sphere_s_twist_and_keeps_its_azimuth() {
        let mut state = pointing((0.0, 0.0, 1.0));
        for drag in [iced::Vector::new(0.5, 0.0), iced::Vector::new(0.0, 0.5)] {
            let _ = state.update(sphere(sphere::Message::Turn(drag)));
        }
        let azimuth = open_sphere(&state).rotation().angles().1;

        // The pole has no azimuth of its own, so it shows the kept one.
        let _ = state.update(set("normal", Type::VecFloat3((0.0, 0.0, 1.0))));

        assert_eq!(
            open_sphere(&state).rotation(),
            Rotation::toward((0.0, 0.0, 1.0), azimuth)
        );
    }

    #[test]
    fn a_new_length_keeps_the_open_sphere_s_twist() {
        let mut state = pointing((0.0, 0.0, 1.0));
        for drag in [iced::Vector::new(0.5, 0.0), iced::Vector::new(0.0, 0.5)] {
            let _ = state.update(sphere(sphere::Message::Turn(drag)));
        }
        let rotation = open_sphere(&state).rotation();

        let instruction = state
            .update(sphere(sphere::Message::Length(3.0)))
            .instruction;

        assert!(matches!(instruction, Some(Instruction::Edited)));
        assert_eq!(open_sphere(&state).rotation(), rotation);
    }

    #[test]
    fn a_field_in_the_popover_edits_the_value() {
        let mut state = picking(Type::Col3((0.0, 0.0, 1.0)));
        let green = Type::Col3((0.0, 1.0, 0.0));

        let instruction = state
            .update(picker(picker::Message::Set(green)))
            .instruction;
        assert!(matches!(instruction, Some(Instruction::Edited)));
        assert_eq!(value(&state), green);

        let instruction = state
            .update(picker(picker::Message::Set(green)))
            .instruction;
        assert!(instruction.is_none());
    }

    #[test]
    fn an_editor_message_for_a_closed_popover_does_nothing() {
        let mut state = vec2s(&["offset", "center"], (1.0, 0.0));
        let turn = || circle(circle::Message::Angle(90.0));

        assert!(state.update(turn()).instruction.is_none());
        assert!(state.editor.is_none());

        let _ = state.update(uniform("center", uniform::Message::Open));
        let open = state.editor.clone();
        assert!(state.update(turn()).instruction.is_none());
        assert_eq!(state.editor, open);

        for uniform in state.uniforms().iter() {
            assert_eq!(uniform.value, Type::VecFloat2((1.0, 0.0)));
        }
    }

    #[test]
    fn opening_a_uniform_without_an_editor_keeps_the_open_one() {
        let mut uniforms = Uniforms::default();
        uniforms.add("offset", Type::VecFloat2((1.0, 0.0))).unwrap();
        uniforms.add("radius", Type::Float(0.5)).unwrap();
        let mut state = State::new(uniforms, None);
        let _ = state.update(uniform("offset", uniform::Message::Open));

        let _ = state.update(uniform("radius", uniform::Message::Open));

        assert_eq!(state.editor.unwrap().0, "offset");
    }

    #[test]
    fn messages_end_typing_except_the_text_s_own_and_the_clock_s() {
        for message in [
            set("offset", Type::VecFloat2((0.0, 1.0))),
            set("offset", Type::VecFloat2((1.0, 0.0))),
            uniform("offset", uniform::Message::Open),
            circle(circle::Message::Angle(90.0)),
            Message::CancelTyping,
            Message::Close,
            Message::New,
            Message::Remove("missing".to_owned()),
            Message::RemoveTime,
        ] {
            let mut state = typing("offset", Type::VecFloat2((1.0, 0.0)), 0, "2");
            let _ = state.update(message.clone());
            assert!(state.typing.is_none(), "{message:?}");
        }
        for message in [
            Message::TypingChanged("3".to_owned()),
            Message::Clock(clock::Message::Toggle),
            uniform("missing", uniform::Message::StartTyping(0)),
        ] {
            let mut state = typing("offset", Type::VecFloat2((1.0, 0.0)), 0, "2");
            let _ = state.update(message.clone());
            assert!(state.typing.is_some(), "{message:?}");
        }
    }
}
