//! The questions bulin asks before it would lose unsaved work or overwrite someone else's.

use iced::Element;
use iced::widget::{button, row, text};

use crate::application::Pending;
use crate::control::dialog::dialog;
use crate::core::folder::Path;
use crate::theme;

/// A question the user answers before bulin goes on.
pub enum Prompt {
    /// `names` have unsaved changes, and `then` would lose them.
    Unsaved { then: Pending, names: Vec<String> },
    /// The folder file `path`, open with unsaved changes, changed or was deleted on disk.
    ChangedOnDisk { path: Path, deleted: bool },
    /// Saving the folder file `path` found it changed or deleted on disk since bulin read it.
    Conflict { path: Path, deleted: bool },
    /// The user asked to delete the folder file or directory `path`.
    Delete { path: Path },
}

/// How the user answered a [`Prompt`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Save,
    Discard,
    Cancel,
    Reload,
    KeepMine,
    Overwrite,
    Delete,
}

impl Prompt {
    /// The question with a button for each answer it takes. The answer that loses work without being
    /// what the question is about stands apart from the others.
    pub fn view(&self) -> Element<'_, Answer> {
        let (title, question, aside, answers): (_, String, Option<_>, &[_]) = match self {
            Prompt::Unsaved { names, .. } => (
                "Unsaved changes",
                match names.as_slice() {
                    [name] => {
                        format!("{name} has unsaved changes. Save them before going on?")
                    }
                    names => format!(
                        "There are unsaved changes in:\n\n{}\n\nSave them before going on?",
                        listed(names)
                    ),
                },
                Some(("Discard", Answer::Discard)),
                &[("Cancel", Answer::Cancel), ("Save", Answer::Save)],
            ),
            Prompt::ChangedOnDisk {
                path,
                deleted: false,
            } => (
                "File changed on disk",
                format!("{path} changed on disk, and you have unsaved changes to it."),
                Some(("Reload", Answer::Reload)),
                &[("Keep mine", Answer::KeepMine)],
            ),
            // There is nothing to reload.
            Prompt::ChangedOnDisk {
                path,
                deleted: true,
            } => (
                "File deleted on disk",
                format!("{path} was deleted on disk. Saving it again recreates it."),
                None,
                &[("Keep mine", Answer::KeepMine)],
            ),
            Prompt::Conflict {
                path,
                deleted: false,
            } => (
                "File changed on disk",
                format!("{path} changed on disk since bulin read it, so it wasn't saved."),
                Some(("Reload", Answer::Reload)),
                &[("Cancel", Answer::Cancel), ("Overwrite", Answer::Overwrite)],
            ),
            Prompt::Conflict {
                path,
                deleted: true,
            } => (
                "File deleted on disk",
                format!("{path} was deleted on disk, so it wasn't saved."),
                None,
                &[("Cancel", Answer::Cancel), ("Overwrite", Answer::Overwrite)],
            ),
            Prompt::Delete { path } => (
                "Delete",
                format!("Delete {path}? This can't be undone."),
                None,
                &[("Cancel", Answer::Cancel), ("Delete", Answer::Delete)],
            ),
        };

        let choice = |(label, answer): (&'static str, Answer)| {
            button(label)
                .padding(theme::BUTTON)
                .style(match answer {
                    Answer::Save | Answer::KeepMine => theme::primary,
                    Answer::Cancel | Answer::Reload => theme::secondary,
                    Answer::Discard | Answer::Overwrite | Answer::Delete => theme::danger,
                })
                .on_press(answer)
                .into()
        };
        let aside = row(aside.map(choice));
        let answers = row(answers.iter().copied().map(choice)).spacing(8);
        dialog(title, text(question), aside, answers)
            .width(420)
            .into()
    }
}

/// `names`, one on each line, the first few when there are many.
fn listed(names: &[String]) -> String {
    const SHOWN: usize = 8;

    let mut lines = names.iter().take(SHOWN).cloned().collect::<Vec<_>>();
    if names.len() > SHOWN {
        lines.push(format!("and {} more", names.len() - SHOWN));
    }
    lines.join("\n")
}
