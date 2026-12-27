//! The project the user works on: its file, whether it has unsaved changes, and saving it.

use iced::Task;

use crate::action::Action;
use crate::core;
use crate::core::folder::same_text;
use crate::core::{Clock, Uniforms};
use crate::file;

pub struct State {
    /// Where the project is saved, once it is.
    file: Option<file::Name>,
    /// The shader as last loaded or saved.
    text: String,
    /// Whether the editor's text differs from `text`, kept current after every change to either.
    text_changed: bool,
    /// Whether the uniforms or the clock were edited since they were last loaded or saved.
    /// Undoing the edit by hand doesn't take it back.
    uniforms_edited: bool,
    is_saving: bool,
}

#[derive(Debug, Clone)]
pub enum Message {
    /// Where the project was saved, with what was saved there.
    Saved(Result<(file::Name, core::Project), file::Error>),
}

pub enum Instruction {
    /// The project was saved.
    Saved,
    /// The project wasn't saved, and why, for the user. A closed dialog gives no reason.
    Failed(Option<String>),
}

/// Where a project is saved.
#[derive(Debug, Clone, Copy)]
pub enum Target {
    /// Its file, or where the user says while it has none.
    File,
    /// Where the user says.
    Picked,
}

impl State {
    /// A project without unsaved changes, whose shader is `text`, saved in `file` when it is.
    pub fn new(file: Option<file::Name>, text: String) -> Self {
        Self {
            file,
            text,
            text_changed: false,
            uniforms_edited: false,
            is_saving: false,
        }
    }

    /// Saves the project made of `shader`, `uniforms` and `clock` to `target`.
    pub fn save(
        &mut self,
        target: Target,
        shader: String,
        uniforms: Uniforms,
        clock: Option<Clock>,
    ) -> Task<Message> {
        self.is_saving = true;
        let file = match target {
            Target::File => self.file.clone(),
            Target::Picked => None,
        };
        let project = core::Project::new(shader, uniforms, clock);
        let json = project.to_json();

        Task::perform(
            async move {
                let name = file::save_project(file, json).await?;
                Ok((name, project))
            },
            Message::Saved,
        )
    }

    /// Applies `message`, with `text` and `uniforms` as the editors hold them now.
    pub fn update(
        &mut self,
        message: Message,
        text: &str,
        uniforms: &Uniforms,
    ) -> Action<Instruction, Message> {
        match message {
            Message::Saved(result) => {
                self.is_saving = false;

                Action::instruction(match result {
                    Ok((name, project)) => {
                        self.file = Some(name);
                        // What was edited while the dialog was open isn't saved.
                        self.text = project.shader;
                        self.text_edited(text);
                        if *uniforms == project.uniforms {
                            self.uniforms_edited = false;
                        }
                        Instruction::Saved
                    }
                    Err(file::Error::DialogClosed) => Instruction::Failed(None),
                    Err(error) => {
                        Instruction::Failed(Some(format!("Could not save the project: {error}")))
                    }
                })
            }
        }
    }

    /// Takes in that the editor now holds `text`, which is unsaved while it differs from the text
    /// last loaded or saved in more than line endings.
    pub fn text_edited(&mut self, text: &str) {
        self.text_changed = !same_text(&self.text, text);
    }

    /// Takes in that the user edited the uniforms or the clock.
    pub fn uniforms_edited(&mut self) {
        self.uniforms_edited = true;
    }

    /// Whether the shader, the uniforms or the clock have unsaved changes.
    pub fn is_dirty(&self) -> bool {
        self.text_changed || self.uniforms_edited
    }

    /// Whether a save runs, its dialog included.
    pub fn is_saving(&self) -> bool {
        self.is_saving
    }

    /// Where the project is saved, once it is.
    pub fn file(&self) -> Option<&file::Name> {
        self.file.as_ref()
    }
}
