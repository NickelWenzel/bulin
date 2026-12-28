//! The row for naming and typing a new uniform.

use iced::widget::{column, combo_box, row, text, text_input};
use iced::{Element, Length};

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
        let input = row![
            text_input("Name...", &self.name)
                .on_input(Message::NameChanged)
                .style(theme::input(check.is_ok() || self.name.is_empty())),
            combo_box(
                &self.types,
                "Select type",
                Some(&self.value),
                Message::Selected,
            ),
        ];
        let problem = match check {
            Err(error) if !self.name.is_empty() => Some(
                text(error.to_string())
                    .size(theme::SMALL)
                    .style(text::danger),
            ),
            _ => None,
        };

        column![input].push(problem).height(Length::Shrink).into()
    }

    pub fn update(&mut self, message: Message) {
        match message {
            Message::Selected(value) => self.value = value,
            Message::NameChanged(name) => self.name = name,
        }
    }
}

impl Default for State {
    fn default() -> Self {
        Self::new()
    }
}
