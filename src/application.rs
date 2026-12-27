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
use crate::{analyzer, core, document, file, folder, layout, menu, settings, uniforms, viewer};
use transition::Drain;

/// matcha's default id for the editor, which takes focus back when a modal closes.
const EDITOR: &str = "matcha-editor";

pub struct Application {
    /// The running language server. It is `None` only inside [`Application::restart`], so the old
    /// server is gone before the next starts.
    analyzer: Option<analyzer::Analyzer>,
    /// Numbers the running analyzer, so events from an earlier one are dropped.
    generation: u64,
    /// Aborts the running analyzer's event stream when replaced.
    analyzer_events: task::Handle,
    document: document::State,
    uniforms: uniforms::State,
    viewer: viewer::State,
    layout: layout::State,
    mode: Mode,
    opener: folder::opener::Opener,
    /// The question the user is answering. Nothing else that would replace work runs until they
    /// do.
    prompt: Option<Prompt>,
    /// What runs once the saves it waits for are done.
    draining: Option<Drain>,
    /// Counts folder openings and analyzer starts, numbering each so results meant for an earlier
    /// one are dropped.
    sessions: u64,
    is_loading: bool,
    modal: Option<Modal>,
    settings: core::Settings,
    /// Whether the settings are being written.
    saving_settings: bool,
    /// Whether the settings changed during the write, so they need writing again.
    settings_stale: bool,
    /// Whether the stored settings couldn't be read, so they are backed up before the first
    /// write replaces them.
    settings_unreadable: bool,
    /// Why the last action failed or what it found, until the next one.
    notice: Option<String>,
}

/// What the layer over the content shows.
enum Modal {
    Menu,
    Settings(settings::State),
}

/// What the editor works on: a project, or a folder of files.
pub enum Mode {
    /// A project, saved in `file` once it has one. `text` is its shader as last loaded or saved,
    /// and `dirty` says its uniforms or clock were edited since.
    Project {
        file: Option<file::Name>,
        dirty: bool,
        text: String,
    },
    Folder(Box<folder::State>),
}

#[derive(Debug, Clone)]
pub enum Message {
    Document(document::Message),
    Uniforms(uniforms::Message),
    Layout(layout::Message),
    Folder(folder::Message),
    Opener(folder::opener::Message),
    Prompt(Answer),
    ShowMenu,
    CloseModal,
    Escape,
    Menu(menu::Message),
    Settings(settings::Message),
    OpenProject,
    OpenFolder,
    CloseFolder,
    FolderSettings {
        session: u64,
        handle: folder::Handle,
        result: Result<String, folder::Error>,
    },
    NewProject,
    SaveProject,
    SaveProjectAs,
    /// Where the project was saved, with the shader and uniforms saved there.
    ProjectSaved(Result<(file::Name, String, core::Uniforms), file::Error>),
    /// The user asked to close the window.
    CloseRequested,
    /// An event of the analyzer with this generation.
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
    pub fn new() -> (Self, Task<Message>) {
        match settings::storage::load() {
            Ok(settings) => Self::with_settings(settings.unwrap_or_default()),
            Err(error) => {
                let (mut application, task) = Self::with_settings(core::Settings::default());
                application.notice = Some(format!("Could not load the settings: {error}"));
                application.settings_unreadable = true;
                (application, task)
            }
        }
    }

    /// Starts on an untitled project with `settings` rather than the stored ones.
    fn with_settings(settings: core::Settings) -> (Self, Task<Message>) {
        let (mut analyzer, events) = analyzer::Analyzer::start(analyzer::Workspace::Scratch);
        let (events, analyzer_events) = Task::run(events, Message::Analyzer.with(0)).abortable();
        let project = core::Project::untitled();
        let mut document = document::State::new(&project.shader, &settings);
        document.attach(&mut analyzer);
        let uniforms = uniforms::State::new(project.uniforms, project.clock);
        let program = core::Program::project(
            document.content(),
            uniforms.uniforms().clone(),
            uniforms.time(),
        );
        analyzer.set_uniforms(&program.uniforms_package());
        let viewer = viewer::State::new(&program);

        let application = Self {
            analyzer: Some(analyzer),
            generation: 0,
            analyzer_events: analyzer_events.abort_on_drop(),
            document,
            uniforms,
            viewer,
            layout: layout::State::new(),
            mode: Mode::Project {
                file: None,
                dirty: false,
                text: project.shader,
            },
            opener: folder::opener::Opener::default(),
            prompt: None,
            draining: None,
            sessions: 0,
            is_loading: false,
            modal: None,
            settings,
            saving_settings: false,
            settings_stale: false,
            settings_unreadable: false,
            notice: None,
        };

        (application, events)
    }
}

/// Why an open, close or file action is refused while a folder's writes finish.
const DRAINING: &str = "Wait until the folder's files are saved.";

/// Why the analyzer is always there to use.
const RUNNING: &str = "invariant: an analyzer runs except inside a restart";

/// The running analyzer.
fn running(analyzer: &mut Option<analyzer::Analyzer>) -> &mut analyzer::Analyzer {
    analyzer.as_mut().expect(RUNNING)
}
