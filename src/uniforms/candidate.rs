//! The panel for naming and typing a new uniform.

use iced::keyboard::{self, key};
use iced::widget::{self, button, column, combo_box, operation, row, text, text_input};
use iced::{Center, Element, Subscription, Task};

use crate::action::Action;
use crate::control::icon::{self, icon};
use crate::control::typing::typing;
use crate::core::uniform::{Error, Type, Uniforms};
use crate::theme;

const NAME: widget::Id = widget::Id::new("candidate-name");
const TYPE: widget::Id = widget::Id::new("candidate-type");

pub struct State {
    types: combo_box::State<Type>,
    value: Type,
    name: String,
    /// Whether the name can be added to the uniforms.
    check: Result<(), Error>,
    /// Whether the user turned to the type by Tab. iced then lists only the types whose names hold
    /// the text in the field, so the field is empty meanwhile.
    is_choosing: bool,
}

#[derive(Debug, Clone)]
pub enum Message {
    Selected(Type),
    NameChanged(String),
    /// The list of types closed.
    Closed,
    /// Turn from the name to the type.
    Next,
    Submit,
    AddTime,
}

pub enum Instruction {
    /// Add a uniform with this name and value.
    Add(String, Type),
    AddTime,
}

impl State {
    /// An empty candidate for `uniforms`, and the task that gives its name the keys.
    pub fn new(uniforms: &Uniforms) -> (Self, Task<Message>) {
        let state = Self {
            types: combo_box::State::new(Type::ALL.to_vec()),
            value: Type::Float(0.0),
            name: String::new(),
            check: uniforms.check(""),
            is_choosing: false,
        };
        (state, operation::focus(NAME))
    }

    /// Takes in `message`, checking the name against the `uniforms` there are.
    pub fn update(
        &mut self,
        message: Message,
        uniforms: &Uniforms,
    ) -> Action<Instruction, Message> {
        match message {
            Message::Selected(value) => {
                self.value = value;
                self.is_choosing = false;
                // Enter adds it from there.
                Action::task(operation::focus(NAME))
            }
            Message::NameChanged(name) => {
                self.check = uniforms.check(&name);
                self.name = name;
                Action::none()
            }
            // iced puts the type's name back over a text that names none, but only when it can
            // say it closed.
            Message::Closed => {
                self.is_choosing = false;
                Action::none()
            }
            Message::Next => {
                self.is_choosing = true;
                Action::task(operation::focus(TYPE))
            }
            Message::Submit if self.check.is_ok() => {
                Action::instruction(Instruction::Add(self.name.clone(), self.value))
            }
            Message::Submit => Action::none(),
            Message::AddTime => Action::instruction(Instruction::AddTime),
        }
    }

    /// The input row, with what is wrong with the typed name below it. `has_time` says whether the
    /// uniforms have `time` already.
    pub fn view(&self, has_time: bool) -> Element<'_, Message> {
        let valid = self.check.is_ok();
        let name = text_input("Name of a new uniform", &self.name)
            .id(NAME)
            .on_input(Message::NameChanged)
            .on_submit(Message::Submit)
            .size(theme::BODY)
            .padding([4, 8])
            .style(theme::input(valid || self.name.is_empty()));
        let kind = (!self.is_choosing).then_some(&self.value);
        let input = row![
            typing(name),
            combo_box(&self.types, "Type", kind, Message::Selected)
                .id(TYPE)
                .width(130)
                .padding([4, 8])
                .on_close(Message::Closed)
                .menu_style(theme::options)
                .input_style(theme::input(true)),
            button("Add")
                .padding(theme::BUTTON)
                .style(theme::secondary)
                .on_press_maybe(valid.then_some(Message::Submit)),
        ]
        .spacing(4)
        .align_y(Center);
        let problem = match &self.check {
            Err(error) if !self.name.is_empty() => Some(
                text(error.to_string())
                    .size(theme::SMALL)
                    .style(text::danger),
            ),
            _ => None,
        };
        let time = (!has_time).then(|| {
            button(
                row![icon(icon::ADD), text("Add time")]
                    .spacing(4)
                    .align_y(Center),
            )
            .padding([3, 8])
            .style(theme::flat)
            .on_press(Message::AddTime)
        });

        column![input, problem, time].spacing(4).into()
    }

    /// Tab, which the name has no use for. The list of types walks its entries with it.
    pub fn subscription(&self) -> Subscription<Message> {
        keyboard::listen().filter_map(|event| match event {
            keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(key::Named::Tab),
                ..
            } => Some(Message::Next),
            _ => None,
        })
    }
}
