mod palette;
mod restore;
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
    analyzer, core, document, documents, file, folder, layout, menu, project, recent, settings,
    theme, titlebar, uniforms, viewer,
};
use restore::Restoring;
use transition::Drain;

pub struct Application {
    analyzer: analyzer::Analyzer,
    /// Aborts the running server's event stream when replaced.
    analyzer_events: task::Handle,
    documents: documents::State,
    uniforms: uniforms::State,
    viewer: viewer::State,
    layout: layout::State,
    titlebar: titlebar::State,
    mode: Mode,
    opener: folder::opener::Opener,
    recent: recent::State,
    /// The tabs of the open folder or project that are still to come back.
    restoring: Option<Restoring>,
    /// The question the user is answering. Nothing else that would replace work runs until they
    /// do.
    prompt: Option<Prompt>,
    /// What runs once the saves it waits for are done.
    draining: Option<Drain>,
    /// Counts folder openings, numbering each so results meant for an earlier one are dropped.
    sessions: u64,
    /// Whether the settings of a folder to open are being read.
    opening_folder: bool,
    menu: menu::State,
    /// The first of two chords, while the second is awaited.
    chord: Option<core::settings::Chord>,
    /// Whether the key is held that has the preview show the document the user works on.
    is_previewing_tab: bool,
    /// The document the preview shows in place of the main shader, with its text when it last
    /// loaded.
    previewed: Option<(documents::Id, String)>,
    modal: Option<Modal>,
    settings: core::Settings,
    /// Whether the system is dark, or the browser on the web.
    is_system_dark: bool,
    settings_writer: settings::Writer,
    /// Why the last action failed or what it found, until the next one.
    notice: Option<String>,
}

/// What the layer over the content shows.
enum Modal {
    Settings(settings::State),
    Palette(crate::palette::State),
    /// Naming a new uniform.
    Candidate(uniforms::candidate::State),
}

/// What the editor works on: a project, or a folder of files.
pub enum Mode {
    Project(project::State),
    Folder(Box<folder::State>),
}

#[derive(Debug, Clone)]
pub enum Message {
    Documents(documents::Message),
    /// Save the document, which Ctrl+S asks for.
    Save,
    Uniforms(uniforms::Message),
    Layout(layout::Message),
    Titlebar(titlebar::Message),
    Project(project::Message),
    Folder(folder::Message),
    Opener(folder::opener::Message),
    Recent(recent::Message),
    /// The files of the tabs this folder or project had, with their texts.
    TabsRead(recent::Place, Vec<(layout::arrangement::Tab, String)>),
    Prompt(Answer),
    CloseModal,
    DismissNotice,
    Escape,
    Menu(menu::Message),
    Settings(settings::Message),
    Palette(crate::palette::Message),
    Candidate(uniforms::candidate::Message),
    /// The files of the folder opened in this session, for the palette.
    FilesListed(u64, Result<Vec<core::folder::Path>, folder::Error>),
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
    /// The user turned to something else than the second of two chords.
    ChordDropped,
    /// The key was released that has the preview show a tab.
    PreviewTabEnded,
    SettingsSaved(Result<(), settings::storage::Error>),
    /// The system says whether it is dark.
    SystemTheme {
        is_dark: bool,
    },
}

impl Application {
    /// Whether the window needs no bar from the system.
    pub const DRAWS_WINDOW_BAR: bool = titlebar::DRAWN;

    pub fn new() -> (Self, Task<Message>) {
        let (mut application, task) = match settings::storage::load() {
            Ok(settings) => Self::with_settings(settings.unwrap_or_default()),
            Err(error) => {
                let (mut application, task) = Self::with_settings(core::Settings::default());
                application.notice = Some(format!("Could not load the settings: {error}"));
                application.settings_writer = settings::Writer::with_unreadable();
                (application, task)
            }
        };

        application.is_system_dark = theme::system::is_dark();
        application.documents.set_dark(application.is_dark());

        application.recent = recent::State::load();
        let Some(last) = application.recent.last().cloned() else {
            return (application, task);
        };
        // The untitled project shows until the last one is read.
        let open = application.opener.open_recent(last);
        (application, Task::batch([task, open.map(Message::Opener)]))
    }

    /// Starts on an untitled project with `settings` rather than the stored ones.
    fn with_settings(settings: core::Settings) -> (Self, Task<Message>) {
        let (mut analyzer, events) = analyzer::Analyzer::start(analyzer::Workspace::Scratch);
        let (events, analyzer_events) =
            Task::run(events, Message::Analyzer.with(analyzer.generation())).abortable();
        let project = core::Project::untitled();
        let mut documents = documents::State::default();
        documents.open_project(&project.shader, &mut analyzer, &settings);
        let uniforms = uniforms::State::new(project.uniforms, project.clock);
        let program = core::Program::project(
            documents.shader(),
            uniforms.uniforms().clone(),
            uniforms.time(),
        );
        analyzer.set_uniforms(&program.uniforms_package());
        let viewer = viewer::State::new(&program);

        let mut layout = layout::State::new();
        layout.follow(documents.tabs());
        documents.take_revealed();

        let mut application = Self {
            analyzer,
            analyzer_events: analyzer_events.abort_on_drop(),
            documents,
            uniforms,
            viewer,
            layout,
            titlebar: titlebar::State::default(),
            mode: Mode::Project(project::State::new(None, project.shader)),
            opener: folder::opener::Opener::default(),
            recent: recent::State::default(),
            restoring: None,
            prompt: None,
            draining: None,
            sessions: 0,
            opening_folder: false,
            menu: menu::State::default(),
            chord: None,
            is_previewing_tab: false,
            previewed: None,
            modal: None,
            settings,
            is_system_dark: false,
            settings_writer: settings::Writer::default(),
            notice: None,
        };
        application.documents.set_dark(application.is_dark());

        (application, events)
    }
}

/// Why an open, close or file action is refused while a folder's writes finish.
const DRAINING: &str = "Wait until the folder's files are saved.";
