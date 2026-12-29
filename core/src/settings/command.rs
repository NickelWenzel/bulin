//! The commands a user can bind to a chord.

use serde::{Deserialize, Serialize};

use super::Chord;

/// A bindable command: one of bulin's own or one of the editor's own actions.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "camelCase")]
pub enum Command {
    NewFile,
    OpenFile,
    SaveFileAs,
    NewProject,
    OpenProject,
    SaveProject,
    SaveProjectAs,
    OpenFolder,
    CloseFolder,
    OpenRecent,
    ToggleInlayHints,
    ToggleWhitespace,
    ToggleMinimap,
    CloseTab,
    NextTab,
    PreviousTab,
    MoveTabRight,
    MoveTabLeft,
    GoBack,
    GoForward,
    FocusMenuBar,
    FocusExplorer,
    ToggleExplorer,
    ShowActions,
    GoToFile,
    FocusPane1,
    FocusPane2,
    FocusPane3,
    FocusPane4,
    FocusPane5,
    FocusPane6,
    FocusPane7,
    FocusPane8,
    FocusPane9,
    ShowPreview,
    ShowUniforms,
    AddUniform,
    ShowMain,
    SetMain,
    /// Lasts while its key is held.
    PreviewTab,
    OpenSettings,
    Undo,
    Redo,
    ToggleComment,
    AddComment,
    RemoveComment,
    DeleteLine,
    AddNextOccurrence,
    SelectAllOccurrences,
    JumpToBracket,
    FindNext,
    FindPrevious,
    TriggerCompletion,
    Format,
    GotoDefinition,
}

/// The editor's built-in chords for actions outside [`Command`] and those that open bulin's menus,
/// in canonical form. Binding one of them hides what it does.
pub const SHADOWED: [&str; 36] = [
    "alt+f",
    "alt+e",
    "alt+v",
    "ctrl+a",
    "ctrl+c",
    "ctrl+v",
    "ctrl+x",
    "ctrl+u",
    "ctrl+[",
    "ctrl+]",
    "ctrl+shift+[",
    "ctrl+shift+]",
    "ctrl+enter",
    "ctrl+shift+enter",
    "ctrl+left",
    "ctrl+right",
    "ctrl+shift+left",
    "ctrl+shift+right",
    "ctrl+home",
    "ctrl+end",
    "ctrl+shift+home",
    "ctrl+shift+end",
    "ctrl+backspace",
    "ctrl+delete",
    "alt+up",
    "alt+down",
    "shift+alt+up",
    "shift+alt+down",
    "ctrl+shift+up",
    "ctrl+shift+down",
    "ctrl+shift+alt+up",
    "ctrl+shift+alt+down",
    "shift+alt+left",
    "shift+alt+right",
    "f8",
    "shift+f8",
];

impl Command {
    pub const ALL: [Command; 55] = [
        Command::NewFile,
        Command::OpenFile,
        Command::SaveFileAs,
        Command::NewProject,
        Command::OpenProject,
        Command::SaveProject,
        Command::SaveProjectAs,
        Command::OpenFolder,
        Command::CloseFolder,
        Command::OpenRecent,
        Command::ToggleInlayHints,
        Command::ToggleWhitespace,
        Command::ToggleMinimap,
        Command::CloseTab,
        Command::NextTab,
        Command::PreviousTab,
        Command::MoveTabRight,
        Command::MoveTabLeft,
        Command::GoBack,
        Command::GoForward,
        Command::FocusMenuBar,
        Command::FocusExplorer,
        Command::ToggleExplorer,
        Command::ShowActions,
        Command::GoToFile,
        Command::FocusPane1,
        Command::FocusPane2,
        Command::FocusPane3,
        Command::FocusPane4,
        Command::FocusPane5,
        Command::FocusPane6,
        Command::FocusPane7,
        Command::FocusPane8,
        Command::FocusPane9,
        Command::ShowPreview,
        Command::ShowUniforms,
        Command::AddUniform,
        Command::ShowMain,
        Command::SetMain,
        Command::PreviewTab,
        Command::OpenSettings,
        Command::Undo,
        Command::Redo,
        Command::ToggleComment,
        Command::AddComment,
        Command::RemoveComment,
        Command::DeleteLine,
        Command::AddNextOccurrence,
        Command::SelectAllOccurrences,
        Command::JumpToBracket,
        Command::FindNext,
        Command::FindPrevious,
        Command::TriggerCompletion,
        Command::Format,
        Command::GotoDefinition,
    ];

    /// The name shown to the user.
    pub fn label(self) -> &'static str {
        match self {
            Self::NewFile => "New File",
            Self::OpenFile => "Open File",
            Self::SaveFileAs => "Save File As",
            Self::NewProject => "New Project",
            Self::OpenProject => "Open Project",
            Self::SaveProject => "Save Project",
            Self::SaveProjectAs => "Save Project As",
            Self::OpenFolder => "Open Folder",
            Self::CloseFolder => "Close Folder",
            Self::OpenRecent => "Open Recent",
            Self::ShowMain => "Show Main Shader",
            Self::SetMain => "Set Tab as Main Shader",
            Self::PreviewTab => "Preview Tab While Held",
            Self::OpenSettings => "Open Settings",
            Self::FocusMenuBar => "Focus Menu Bar",
            Self::FocusExplorer => "Focus Explorer",
            Self::ToggleExplorer => "Toggle Explorer",
            Self::ShowActions => "Show All Actions",
            Self::GoToFile => "Go to File",
            Self::ToggleInlayHints => "Toggle Inlay Hints",
            Self::ToggleWhitespace => "Toggle Whitespace",
            Self::ToggleMinimap => "Toggle Minimap",
            Self::CloseTab => "Close Tab",
            Self::NextTab => "Next Tab",
            Self::PreviousTab => "Previous Tab",
            Self::MoveTabRight => "Move Tab to Next Pane",
            Self::MoveTabLeft => "Move Tab to Previous Pane",
            Self::GoBack => "Go Back",
            Self::GoForward => "Go Forward",
            Self::FocusPane1 => "Focus Pane 1",
            Self::FocusPane2 => "Focus Pane 2",
            Self::FocusPane3 => "Focus Pane 3",
            Self::FocusPane4 => "Focus Pane 4",
            Self::FocusPane5 => "Focus Pane 5",
            Self::FocusPane6 => "Focus Pane 6",
            Self::FocusPane7 => "Focus Pane 7",
            Self::FocusPane8 => "Focus Pane 8",
            Self::FocusPane9 => "Focus Pane 9",

            Self::ShowPreview => "Show Preview",
            Self::ShowUniforms => "Show Uniforms",
            Self::AddUniform => "Add Uniform",
            Self::Undo => "Undo",
            Self::Redo => "Redo",
            Self::ToggleComment => "Toggle Line Comment",
            Self::AddComment => "Add Line Comment",
            Self::RemoveComment => "Remove Line Comment",
            Self::DeleteLine => "Delete Line",
            Self::AddNextOccurrence => "Add Next Occurrence",
            Self::SelectAllOccurrences => "Select All Occurrences",
            Self::JumpToBracket => "Jump to Bracket",
            Self::FindNext => "Find Next",
            Self::FindPrevious => "Find Previous",
            Self::TriggerCompletion => "Trigger Completion",
            Self::Format => "Format Document",
            Self::GotoDefinition => "Go to Definition",
        }
    }

    /// The chords the command has until the user rebinds it. The editor commands' defaults are
    /// the editor's built-in chords. Browsers keep Ctrl+W, Ctrl+Shift+W, Ctrl+Shift+I and
    /// Ctrl+I for themselves, so the toggles use Ctrl+Alt, which is no AltGr character on common
    /// layouts, and a tab closes with Alt+W there. They also keep Ctrl+PageUp and Ctrl+PageDown, so
    /// Alt turns the tabs there, as it opens what Ctrl+N and Ctrl+R would. VS Code has no projects,
    /// whose commands use the chords of a file's with Ctrl+Alt.
    pub fn defaults(self) -> Vec<Chord> {
        let chords: &[&str] = match self {
            Self::NewFile if cfg!(target_arch = "wasm32") => &["alt+n"],
            Self::NewFile => &["ctrl+n"],
            Self::OpenFile => &["ctrl+o"],
            Self::SaveFileAs => &["ctrl+shift+s"],
            Self::NewProject => &["ctrl+alt+n"],
            Self::OpenProject => &["ctrl+alt+o"],
            Self::SaveProject => &["ctrl+alt+s"],
            Self::SaveProjectAs => &["ctrl+shift+alt+s"],
            Self::OpenFolder => &["ctrl+k ctrl+o"],
            Self::CloseFolder => &["ctrl+k f"],
            Self::OpenRecent if cfg!(target_arch = "wasm32") => &["alt+r"],
            Self::OpenRecent => &["ctrl+r"],
            Self::ShowMain => &["ctrl+alt+m"],
            Self::SetMain => &["ctrl+shift+alt+m"],
            Self::PreviewTab => &["f9"],
            Self::OpenSettings => &["ctrl+,"],
            Self::FocusMenuBar => &["f10"],
            Self::FocusExplorer => &["ctrl+e", "ctrl+0"],
            Self::ToggleExplorer => &["ctrl+b"],
            Self::ShowActions => &["ctrl+shift+p", "f1"],
            Self::GoToFile => &["ctrl+p"],
            Self::ToggleInlayHints => &["ctrl+alt+i"],
            Self::ToggleWhitespace => &["ctrl+alt+w"],
            Self::CloseTab if cfg!(target_arch = "wasm32") => &["alt+w"],
            Self::CloseTab => &["ctrl+w"],
            Self::NextTab if cfg!(target_arch = "wasm32") => &["alt+pagedown"],
            Self::NextTab => &["ctrl+pagedown"],
            Self::PreviousTab if cfg!(target_arch = "wasm32") => &["alt+pageup"],
            Self::PreviousTab => &["ctrl+pageup"],
            Self::MoveTabRight => &["ctrl+alt+right"],
            Self::MoveTabLeft => &["ctrl+alt+left"],
            Self::GoBack => &["ctrl+alt+-"],
            Self::GoForward => &["ctrl+shift+-"],
            Self::FocusPane1 => &["ctrl+1"],
            Self::FocusPane2 => &["ctrl+2"],
            Self::FocusPane3 => &["ctrl+3"],
            Self::FocusPane4 => &["ctrl+4"],
            Self::FocusPane5 => &["ctrl+5"],
            Self::FocusPane6 => &["ctrl+6"],
            Self::FocusPane7 => &["ctrl+7"],
            Self::FocusPane8 => &["ctrl+8"],
            Self::FocusPane9 => &["ctrl+9"],

            Self::ShowPreview => &["ctrl+alt+p"],
            Self::ShowUniforms => &["ctrl+alt+u"],
            Self::AddUniform | Self::ToggleMinimap => &[],
            Self::Undo => &["ctrl+z"],
            Self::Redo => &["ctrl+y", "ctrl+shift+z"],
            Self::ToggleComment => &["ctrl+/"],
            Self::AddComment => &["ctrl+k ctrl+c"],
            Self::RemoveComment => &["ctrl+k ctrl+u"],
            Self::DeleteLine => &["ctrl+shift+k"],
            Self::AddNextOccurrence => &["ctrl+d"],
            Self::SelectAllOccurrences => &["ctrl+shift+l"],
            Self::JumpToBracket => &["ctrl+shift+\\"],
            Self::FindNext => &["f3"],
            Self::FindPrevious => &["shift+f3"],
            Self::TriggerCompletion => &["ctrl+space"],
            Self::Format => &["shift+alt+f"],
            Self::GotoDefinition => &["f12"],
        };
        chords
            .iter()
            .map(|text| text.parse().expect("invariant: default chords parse"))
            .collect()
    }

    /// Whether the editor recognizes the command's chord, rather than bulin.
    pub fn is_editor(self) -> bool {
        !matches!(
            self,
            Self::NewFile
                | Self::OpenFile
                | Self::SaveFileAs
                | Self::NewProject
                | Self::OpenProject
                | Self::SaveProject
                | Self::SaveProjectAs
                | Self::OpenFolder
                | Self::CloseFolder
                | Self::OpenRecent
                | Self::ShowMain
                | Self::SetMain
                | Self::PreviewTab
                | Self::OpenSettings
                | Self::FocusMenuBar
                | Self::FocusExplorer
                | Self::ToggleExplorer
                | Self::ShowActions
                | Self::GoToFile
                | Self::ToggleInlayHints
                | Self::ToggleWhitespace
                | Self::ToggleMinimap
                | Self::CloseTab
                | Self::NextTab
                | Self::PreviousTab
                | Self::MoveTabRight
                | Self::MoveTabLeft
                | Self::GoBack
                | Self::GoForward
                | Self::ShowPreview
                | Self::ShowUniforms
                | Self::AddUniform
                | Self::AddComment
                | Self::RemoveComment
                | Self::FindNext
                | Self::FindPrevious
        ) && self.pane().is_none()
    }

    /// Which pane the command focuses, counted from one.
    pub fn pane(self) -> Option<usize> {
        match self {
            Self::FocusPane1 => Some(1),
            Self::FocusPane2 => Some(2),
            Self::FocusPane3 => Some(3),
            Self::FocusPane4 => Some(4),
            Self::FocusPane5 => Some(5),
            Self::FocusPane6 => Some(6),
            Self::FocusPane7 => Some(7),
            Self::FocusPane8 => Some(8),
            Self::FocusPane9 => Some(9),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_shadowed_chords_are_bindable() {
        for command in Command::ALL {
            for chord in command.defaults() {
                assert_eq!(chord.check(), Ok(()), "{chord}");
            }
        }
        for text in SHADOWED {
            let chord: Chord = text.parse().unwrap();
            assert_eq!(chord.to_string(), text, "canonical");
            assert_eq!(chord.check(), Ok(()), "{chord}");
        }
    }

    #[test]
    fn no_default_shadows_a_built_in() {
        for command in Command::ALL {
            for chord in command.defaults() {
                assert!(!SHADOWED.contains(&chord.to_string().as_str()), "{chord}");
            }
        }
    }

    #[test]
    fn commands_serialize_in_camel_case() {
        assert_eq!(
            serde_json::to_string(&Command::ToggleInlayHints).unwrap(),
            r#""toggleInlayHints""#
        );
    }
}
