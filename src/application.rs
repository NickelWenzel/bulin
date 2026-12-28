mod subscription;
#[cfg(test)]
mod tests;
mod transition;
mod update;
mod view;

pub use transition::Pending;

use iced::task;
use iced::{Function, Task, keyboard};
use matcha_iced::lsp;

use crate::prompt::{Answer, Prompt};
use crate::{
    analyzer, core, document, file, folder, layout, menu, project, settings, theme, titlebar,
    uniforms, viewer,
};
use transition::Drain;

/// matcha's default id for the editor, which takes focus back when a modal closes.
const EDITOR: &str = "matcha-editor";

pub struct Application {
    analyzer: analyzer::Analyzer,
    /// Aborts the running server's event stream when replaced.
    analyzer_events: task::Handle,
    document: document::State,
    uniforms: uniforms::State,
    viewer: viewer::State,
    layout: layout::State,
    titlebar: titlebar::State,
    mode: Mode,
    opener: folder::opener::Opener,
    /// The question the user is answering. Nothing else that would replace work runs until they
    /// do.
    prompt: Option<Prompt>,
    /// What runs once the saves it waits for are done.
    draining: Option<Drain>,
    /// Counts folder openings, numbering each so results meant for an earlier one are dropped.
    sessions: u64,
    /// Whether the settings of a folder to open are being read.
    opening_folder: bool,
    /// The menu of the menu bar that is open.
    menu: Option<menu::Title>,
    modal: Option<Modal>,
    settings: core::Settings,
    settings_writer: settings::Writer,
    /// Why the last action failed or what it found, until the next one.
    notice: Option<String>,
}

/// What the layer over the content shows.
enum Modal {
    Settings(settings::State),
}

/// What the editor works on: a project, or a folder of files.
pub enum Mode {
    Project(project::State),
    Folder(Box<folder::State>),
}

#[derive(Debug, Clone)]
pub enum Message {
    Document(document::Message),
    /// Save the document, which Ctrl+S asks for.
    Save,
    Uniforms(uniforms::Message),
    Layout(layout::Message),
    Titlebar(titlebar::Message),
    Project(project::Message),
    Folder(folder::Message),
    Opener(folder::opener::Message),
    Prompt(Answer),
    CloseModal,
    DismissNotice,
    Escape,
    Menu(menu::Message),
    Settings(settings::Message),
    FolderSettings {
        session: u64,
        handle: folder::Handle,
        result: Result<String, folder::Error>,
    },
    /// The user asked to close the window.
    CloseRequested,
    /// An event of the analyzer's server with this generation.
    Analyzer(u64, lsp::client::Event),
    /// A key no widget took, which may be a shortcut bulin handles.
    KeyPressed {
        key: keyboard::Key,
        physical: keyboard::key::Physical,
        modifiers: keyboard::Modifiers,
    },
    SettingsSaved(Result<(), settings::storage::Error>),
}

impl Application {
    /// Whether the window needs no bar from the system.
    pub const DRAWS_WINDOW_BAR: bool = titlebar::DRAWN;

    pub fn new() -> (Self, Task<Message>) {
        match settings::storage::load() {
            Ok(settings) => Self::with_settings(settings.unwrap_or_default()),
            Err(error) => {
                let (mut application, task) = Self::with_settings(core::Settings::default());
                application.notice = Some(format!("Could not load the settings: {error}"));
                application.settings_writer = settings::Writer::with_unreadable();
                (application, task)
            }
        }
    }

    /// Starts on an untitled project with `settings` rather than the stored ones.
    fn with_settings(settings: core::Settings) -> (Self, Task<Message>) {
        let (mut analyzer, events) = analyzer::Analyzer::start(analyzer::Workspace::Scratch);
        let (events, analyzer_events) =
            Task::run(events, Message::Analyzer.with(analyzer.generation())).abortable();
        let project = core::Project::untitled();
        let mut document = document::State::new(&settings);
        document.open(
            document::Location::Untitled,
            &project.shader,
            &mut analyzer,
            &settings,
        );
        let uniforms = uniforms::State::new(project.uniforms, project.clock);
        let program = core::Program::project(
            document.content(),
            uniforms.uniforms().clone(),
            uniforms.time(),
        );
        analyzer.set_uniforms(&program.uniforms_package());
        let viewer = viewer::State::new(&program);

        let application = Self {
            analyzer,
            analyzer_events: analyzer_events.abort_on_drop(),
            document,
            uniforms,
            viewer,
            layout: layout::State::new(),
            titlebar: titlebar::State::default(),
            mode: Mode::Project(project::State::new(None, project.shader)),
            opener: folder::opener::Opener::default(),
            prompt: None,
            draining: None,
            sessions: 0,
            opening_folder: false,
            menu: None,
            modal: None,
            settings,
            settings_writer: settings::Writer::default(),
            notice: None,
        };

        (application, events)
    }
}

/// Why an open, close or file action is refused while a folder's writes finish.
const DRAINING: &str = "Wait until the folder's files are saved.";
