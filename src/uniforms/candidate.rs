//! The row for naming and typing a new uniform.

use iced::Element;
use iced::widget::{button, column, combo_box, row, text, text_input};

use crate::core::uniform::{Error, Type, Uniforms};
use crate::theme;

pub struct State {
    types: combo_box::State<Type>,
    value: Type,
    name: String,
}

#[derive(Debug, Clone)]
pub enum Message {
    Selected(Type),
    NameChanged(String),
    /// The list of types closed.
    Closed,
    /// Add the uniform, which the parent does.
    Submit,
}

impl State {
    pub fn new() -> Self {
        Self {
            types: combo_box::State::new(Type::ALL.to_vec()),
            value: Type::Float(0.0),
            name: String::default(),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Adds the candidate to `uniforms` and clears its name for the next one.
    pub fn submit(&mut self, uniforms: &mut Uniforms) -> Result<(), Error> {
        uniforms.add(&self.name, self.value)?;
        self.name.clear();
        Ok(())
    }

    /// The input row, with `check`'s complaint about the typed name below it.
    pub fn view<'a>(&'a self, check: &Result<(), Error>) -> Element<'a, Message> {
        let valid = check.is_ok();
        let input = row![
            text_input("Name of a new uniform", &self.name)
                .on_input(Message::NameChanged)
                .on_submit(Message::Submit)
                .padding([3, 6])
                .style(theme::input(valid || self.name.is_empty())),
            combo_box(&self.types, "Type", Some(&self.value), Message::Selected,)
                .width(130)
                .padding([3, 6])
                .on_close(Message::Closed)
                .menu_style(theme::options)
                .input_style(theme::input(true)),
            button("Add")
                .padding(theme::BUTTON)
                .style(theme::secondary)
                .on_press_maybe(valid.then_some(Message::Submit)),
        ]
        .spacing(4);
        let problem = match check {
            Err(error) if !self.name.is_empty() => Some(
                text(error.to_string())
                    .size(theme::SMALL)
                    .style(text::danger),
            ),
            _ => None,
        };

        column![input, problem].spacing(4).into()
    }

    pub fn update(&mut self, message: Message) {
        match message {
            Message::Selected(value) => self.value = value,
            Message::NameChanged(name) => self.name = name,
            // iced puts the type's name back over a text that names none, but only when it can
            // say it closed.
            Message::Closed => {}
            Message::Submit => {}
        }
    }
}

impl Default for State {
    fn default() -> Self {
        Self::new()
    }
}
