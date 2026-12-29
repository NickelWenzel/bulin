use std::sync::Arc;
use std::time::Duration;
use std::{fs, io, thread};

use iced::Task;
use iced::advanced::subscription;
use iced::advanced::widget::{Tree, tree};
use iced::futures::{FutureExt, StreamExt, stream};
use iced::keyboard::{self, Key, Modifiers, key};
use iced::time::Instant;
use iced::{event, window};

use tempfile::TempDir;

use super::transition::Step;
use super::{
    Application, DRAINING, Drain, Message, Modal, Mode, Pending, analyzer, document, documents,
    folder, uniforms,
};
use crate::core;
use crate::core::folder::{Change, Entry, Expect, Kind, Path, SETTINGS, Settings};
use crate::core::uniform::Type;
use crate::core::{Project, Uniforms};
use crate::explorer;
use crate::file;
use crate::layout;
use crate::menu;
use crate::palette;
use crate::project;
use crate::prompt::{Answer, Prompt};
use crate::recent;
use crate::settings;
use crate::titlebar;

const MAIN: &str = "import package::lib::shade;\n\
    fn mainBulin(pixel: bulin::Pixel) -> vec4<f32> {\n\
        return shade(pixel.uv);\n\
    }\n";
const LIB: &str = "fn shade(uv: vec2<f32>) -> vec4<f32> {\n\
        return vec4<f32>(uv, 0.0, 1.0);\n\
    }\n";
/// A shader told apart by its color.
const COLORED: &str = "fn mainBulin(pixel: bulin::Pixel) -> vec4<f32> { return vec4<f32>(0.123); }";
const OTHER: &str = "fn unused() -> f32 {\n    return 1.0;\n}\n";

fn path(text: &str) -> Path {
    Path::new(text).unwrap()
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap()
}

/// A folder whose main file imports `lib.wesl`, next to `other.wesl`.
fn folder() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    let settings = Settings::new(Some(path("main.wesl")), Uniforms::default(), None);
    fs::create_dir(dir.path().join(".bulin")).unwrap();
    for (file, text) in [
        ("main.wesl", MAIN),
        ("lib.wesl", LIB),
        ("other.wesl", OTHER),
        (SETTINGS, &settings.to_json()),
    ] {
        fs::write(dir.path().join(file), text).unwrap();
    }
    dir
}

/// Drives the app the way the runtime would, running tasks through the storage functions.
struct Driver {
    app: Application,
    runtime: tokio::runtime::Runtime,
    /// The task the last update returned, which the driver doesn't run.
    task: Task<Message>,
}

impl Driver {
    fn new() -> Self {
        Self {
            app: Application::new().0,
            runtime: runtime(),
            task: Task::none(),
        }
    }

    fn update(&mut self, message: Message) {
        self.task = self.app.update(message, Instant::now());

        // The project stores whether its text is unsaved, so a change that doesn't reach it could
        // be lost without a question.
        if let Mode::Project(state) = &mut self.app.mode {
            let stored = state.is_dirty();
            state.text_edited(&self.app.documents.shader());
            assert_eq!(
                state.is_dirty(),
                stored,
                "the project follows the editor's text"
            );
        }
    }

    /// Picks the folder at `dir` and, once the app reads its settings, hands them over.
    fn open(&mut self, dir: &TempDir) {
        let root = dir.path().to_owned();
        self.update(Message::Opener(folder::opener::Message::FolderPicked(
            Some(root.clone()),
        )));
        // Only a pick that isn't refused or waiting for the queue reads the settings.
        if self.app.draining.is_some() || !self.app.opening_folder {
            return;
        }
        self.settings(&root);
    }

    /// Reads the settings of the folder at `root`, as opening it does.
    fn settings(&mut self, root: &std::path::Path) {
        let handle = folder::Handle::new(root.to_owned());
        let result = self
            .runtime
            .block_on(folder::read(handle.clone(), path(SETTINGS)));
        self.update(Message::FolderSettings {
            session: self.app.sessions,
            handle,
            result,
        });
    }

    /// Runs the folder's ops until none is left, returning the path each one wrote, created,
    /// moved or removed.
    fn pump(&mut self) -> Vec<String> {
        let mut done = Vec::new();
        loop {
            let Mode::Folder(state) = &self.app.mode else {
                return done;
            };
            let Some(op) = state.in_flight().cloned() else {
                return done;
            };
            let session = self.app.sessions;
            let message = match op {
                folder::Op::Write(write) => {
                    done.push(write.path.as_str().to_owned());
                    let result = self.runtime.block_on(folder::write(
                        write.handle,
                        write.path.clone(),
                        write.text.clone(),
                        write.expect.clone(),
                    ));
                    folder::Message::Wrote {
                        session,
                        path: write.path,
                        text: write.text,
                        expect: write.expect,
                        result,
                    }
                }
                folder::Op::CreateDir { handle, path } => {
                    done.push(path.as_str().to_owned());
                    let result = self
                        .runtime
                        .block_on(folder::create_dir(handle, path.clone()));
                    folder::Message::DirCreated {
                        session,
                        path,
                        result,
                    }
                }
                folder::Op::Rename { handle, from, to } => {
                    done.push(from.as_str().to_owned());
                    let result =
                        self.runtime
                            .block_on(folder::rename(handle, from.clone(), to.clone()));
                    folder::Message::Renamed {
                        session,
                        from,
                        to,
                        result,
                    }
                }
                folder::Op::Remove { handle, path } => {
                    done.push(path.as_str().to_owned());
                    let result = self.runtime.block_on(folder::remove(handle, path.clone()));
                    folder::Message::Removed {
                        session,
                        path,
                        result,
                    }
                }
            };
            self.update(Message::Folder(message));
        }
    }

    /// Reports the files of `dir` that exist, as the watcher's scan does.
    fn scan(&mut self, dir: &TempDir, session: u64) {
        let scan = ["main.wesl", "lib.wesl", "other.wesl", "wesl.toml"]
            .into_iter()
            .filter_map(|file| {
                let text = fs::read_to_string(dir.path().join(file)).ok()?;
                Some((path(file), Some(text)))
            })
            .collect();
        self.update(Message::Folder(folder::Message::Watched(
            session,
            folder::Watched::Scan(scan),
        )));
    }

    fn changes(&mut self, changes: Vec<Change>) {
        self.update(Message::Folder(folder::Message::Watched(
            self.app.sessions,
            folder::Watched::Changes(changes),
        )));
    }

    /// Opens `dir` and runs its first writes and scan.
    fn enter(&mut self, dir: &TempDir) {
        self.open(dir);
        self.pump();
        self.scan(dir, self.app.sessions);
    }

    fn explore(&mut self, message: explorer::Message) {
        self.update(Message::Folder(folder::Message::Explorer(message)));
    }

    fn type_text(&mut self, text: &str) {
        for character in text.chars() {
            self.edit(document::Message::Editor(matcha_iced::Event::Editor(
                matcha_iced::Action::Type(character),
            )));
        }
    }

    /// Sends `message` to the active document.
    fn edit(&mut self, message: document::Message) {
        let (id, _) = self.app.documents.active().expect("a document is open");
        self.update(Message::Documents(documents::Message::Document(
            id, message,
        )));
    }

    fn document(&self) -> &document::State {
        self.app.documents.active().expect("a document is open").1
    }

    /// The text of the active document, empty when none is open.
    fn content(&self) -> String {
        self.app
            .documents
            .active()
            .map(|(_, document)| document.content())
            .unwrap_or_default()
    }

    fn save(&mut self) {
        self.update(Message::Save);
    }

    fn is_folder(&self) -> bool {
        matches!(self.app.mode, Mode::Folder(_))
    }

    fn answer(&mut self, answer: Answer) {
        self.update(Message::Prompt(answer));
    }

    /// Runs the last update's task to its end, returning the messages it produced.
    fn outputs(&mut self) -> Vec<Message> {
        let task = std::mem::replace(&mut self.task, Task::none());
        let Some(stream) = iced_runtime::task::into_stream(task) else {
            return Vec::new();
        };
        self.runtime.block_on(
            stream
                .filter_map(|action| async move {
                    match action {
                        iced_runtime::Action::Output(message) => Some(message),
                        _ => None,
                    }
                })
                .collect(),
        )
    }

    /// Whether the last update's task exits the app.
    fn exits(&mut self) -> bool {
        let task = std::mem::replace(&mut self.task, Task::none());
        let Some(mut stream) = iced_runtime::task::into_stream(task) else {
            return false;
        };
        while let Some(Some(action)) = stream.next().now_or_never() {
            if matches!(action, iced_runtime::Action::Exit) {
                return true;
            }
        }
        false
    }
}

/// Presses Ctrl+Alt with the letter `c`, as no widget took it.
fn press_ctrl_alt(app: &mut Application, c: &str, code: key::Code) {
    let _ = app.update(
        Message::KeyPressed {
            key: Key::Character(c.into()),
            physical: key::Physical::Code(code),
            modifiers: Modifiers::CTRL | Modifiers::ALT,
        },
        Instant::now(),
    );
}

fn changed(file: &str, text: &str) -> Change {
    Change::Changed {
        path: path(file),
        text: Some(text.to_owned()),
    }
}

/// The address of a node's widget state, which stays the same only while iced keeps it.
fn state_address(tree: &Tree) -> Option<*const ()> {
    match &tree.state {
        tree::State::Some(state) => Some(&**state as *const _ as *const ()),
        tree::State::None => None,
    }
}

/// Whether showing `modal` over the content keeps the content's widget state.
fn keeps_the_content_state(modal: Modal) -> bool {
    let (mut app, _) = Application::with_settings(core::Settings::default());
    let mut tree = Tree::empty();
    tree.diff(&mut app.view());
    let root = tree.tag;
    let content = state_address(&tree.children[0]);

    app.modal = Some(modal);
    tree.diff(&mut app.view());

    // A root of another kind would make iced rebuild the whole tree and drop its state.
    tree.tag == root && content.is_some() && state_address(&tree.children[0]) == content
}

#[test]
fn opening_the_settings_keeps_the_content_state() {
    assert!(keeps_the_content_state(Modal::Settings(
        settings::State::new()
    )));
}

#[test]
fn a_shortcut_toggle_survives_a_change_in_the_open_settings() {
    let (mut app, _) = Application::with_settings(core::Settings::default());
    let _ = app.update(Message::Menu(menu::Message::Settings), Instant::now());
    let hints = app.settings.editor.inlay_hints;
    let whitespace = app.settings.editor.render_whitespace;

    press_ctrl_alt(&mut app, "i", key::Code::KeyI);
    let _ = app.update(
        Message::Settings(settings::Message::ToggleWhitespace(!whitespace)),
        Instant::now(),
    );

    assert!(matches!(app.modal, Some(Modal::Settings(_))));
    assert_eq!(app.settings.editor.inlay_hints, !hints);
    assert_eq!(app.settings.editor.render_whitespace, !whitespace);
}

#[test]
fn the_window_follows_the_system_until_a_theme_is_chosen() {
    let (mut app, _) = Application::with_settings(core::Settings::default());
    let mut send = |message| {
        let _ = app.update(message, Instant::now());
        app.theme().palette().is_dark
    };

    assert!(send(Message::SystemTheme { is_dark: true }));
    assert!(!send(Message::SystemTheme { is_dark: false }));

    let _ = send(Message::Menu(menu::Message::Settings));
    let choose = |theme| Message::Settings(settings::Message::Theme(theme));
    assert!(send(choose(core::settings::Theme::Dark)));
    assert!(send(Message::SystemTheme { is_dark: false }));
    assert!(!send(choose(core::settings::Theme::Light)));
    assert!(!send(Message::SystemTheme { is_dark: true }));

    // What the system changed to meanwhile counts again.
    assert!(send(choose(core::settings::Theme::System)));
    assert!(app.settings_writer.is_saving());
}

#[test]
fn the_inlay_hints_shortcut_toggles_and_saves_them() {
    let (mut app, _) = Application::with_settings(core::Settings::default());
    let shown = app.settings.editor.inlay_hints;

    press_ctrl_alt(&mut app, "i", key::Code::KeyI);

    assert_eq!(app.settings.editor.inlay_hints, !shown);
    assert!(app.settings_writer.is_saving());
}

#[test]
fn a_rebound_toggle_answers_its_new_chord_only() {
    let mut settings = core::Settings::default();
    settings.keybindings.set(
        core::settings::Command::ToggleWhitespace,
        "ctrl+alt+e".parse().unwrap(),
    );
    let (mut app, _) = Application::with_settings(settings);
    let shown = app.settings.editor.render_whitespace;

    press_ctrl_alt(&mut app, "w", key::Code::KeyW);
    assert_eq!(app.settings.editor.render_whitespace, shown);

    press_ctrl_alt(&mut app, "e", key::Code::KeyE);
    assert_eq!(app.settings.editor.render_whitespace, !shown);
}

#[test]
fn a_chord_recorded_in_the_settings_is_bound_and_saved() {
    let (mut app, _) = Application::with_settings(core::Settings::default());
    let command = core::settings::Command::ToggleWhitespace;
    let _ = app.update(Message::Menu(menu::Message::Settings), Instant::now());
    let _ = app.update(
        Message::Settings(settings::Message::Record(command)),
        Instant::now(),
    );
    assert!(matches!(&app.modal, Some(Modal::Settings(state)) if state.is_recording()));

    let _ = app.update(
        Message::Settings(settings::Message::Recorded {
            key: Key::Character("e".into()),
            physical: key::Physical::Code(key::Code::KeyE),
            modifiers: Modifiers::CTRL,
        }),
        Instant::now(),
    );

    assert!(matches!(&app.modal, Some(Modal::Settings(state)) if !state.is_recording()));
    assert_eq!(
        app.settings.keybindings.chords(command),
        ["ctrl+e".parse().unwrap()]
    );
    assert!(app.settings_writer.is_saving());
}

#[test]
fn cancelling_a_recording_keeps_the_binding_and_the_settings_open() {
    let (mut app, _) = Application::with_settings(core::Settings::default());
    let _ = app.update(Message::Menu(menu::Message::Settings), Instant::now());
    let _ = app.update(
        Message::Settings(settings::Message::Record(
            core::settings::Command::ToggleWhitespace,
        )),
        Instant::now(),
    );

    let _ = app.update(
        Message::Settings(settings::Message::CancelRecording),
        Instant::now(),
    );

    assert!(matches!(&app.modal, Some(Modal::Settings(state)) if !state.is_recording()));
    assert_eq!(
        app.settings.keybindings,
        core::Settings::default().keybindings
    );
    assert!(!app.settings_writer.is_saving());
}

#[test]
fn a_change_during_a_save_is_saved_after_it() {
    let (mut app, _) = Application::with_settings(core::Settings::default());

    press_ctrl_alt(&mut app, "i", key::Code::KeyI);
    press_ctrl_alt(&mut app, "w", key::Code::KeyW);
    assert!(app.settings_writer.is_saving());
    assert!(app.settings_writer.is_stale());

    let _ = app.update(Message::SettingsSaved(Ok(())), Instant::now());
    assert!(app.settings_writer.is_saving());
    assert!(!app.settings_writer.is_stale());
}

#[test]
fn a_failed_settings_write_says_which_step_failed() {
    let (mut app, _) = Application::with_settings(core::Settings::default());
    app.settings_writer = settings::Writer::with_unreadable();
    let error = settings::storage::Error::Io(Arc::new(io::Error::other("disk full")));

    for (error, notice) in [
        (
            settings::storage::Error::BackUp(Box::new(error.clone())),
            "Could not back up the settings: could not reach the settings file: disk full",
        ),
        (
            error,
            "Could not save the settings: could not reach the settings file: disk full",
        ),
    ] {
        press_ctrl_alt(&mut app, "i", key::Code::KeyI);
        assert!(app.settings_writer.is_saving(), "a change tries again");

        let _ = app.update(Message::SettingsSaved(Err(error)), Instant::now());
        assert_eq!(app.notice.as_deref(), Some(notice));
        assert!(!app.settings_writer.is_saving());
        assert!(app.settings_writer.backs_up());
    }
}

#[test]
fn open_folder_set_main_save_recompiles_only_for_relevant_modules() {
    let dir = folder();
    let mut driver = Driver::new();

    driver.enter(&dir);
    assert!(driver.is_folder());
    assert_eq!(driver.content(), MAIN);
    assert_eq!(driver.app.viewer.error(), None);

    driver.type_text("@");
    assert_eq!(driver.app.viewer.error(), None, "typing doesn't recompile");
    driver.save();
    driver.pump();
    let error = driver
        .app
        .viewer
        .error()
        .expect("saving recompiles")
        .to_owned();
    assert!(error.starts_with("main.wesl"), "{error}");
    assert!(!driver.document().is_dirty());

    let broken = format!("@{MAIN}");
    driver.changes(vec![changed("main.wesl", &broken)]);
    assert!(!driver.document().is_dirty());
    assert_eq!(driver.app.notice, None);

    driver.changes(vec![changed("main.wesl", MAIN)]);
    assert_eq!(driver.content(), MAIN, "a clean document reloads");
    assert_eq!(driver.app.viewer.error(), None);

    driver.app.viewer.fail("unchanged".to_owned());
    driver.changes(vec![changed("other.wesl", "broken(")]);
    assert_eq!(driver.app.viewer.error(), Some("unchanged"));
    driver.changes(vec![changed("lib.wesl", &LIB.replace("0.0", "0.5"))]);
    assert_eq!(driver.app.viewer.error(), None);
}

#[test]
fn nothing_compiles_before_the_first_scan() {
    let dir = folder();
    let mut driver = Driver::new();

    driver.open(&dir);
    driver.pump();
    assert_eq!(driver.app.viewer.error(), Some("Loading the folder…"));

    driver.scan(&dir, driver.app.sessions);
    assert_eq!(driver.app.viewer.error(), None);
}

#[test]
fn write_queue_order_and_stale_results() {
    let (a, b) = (folder(), folder());
    let mut driver = Driver::new();
    driver.open(&a);

    assert_eq!(
        driver.pump(),
        [
            ".bulin/bulin/wesl.toml",
            ".bulin/bulin/package.wesl",
            ".bulin/uniforms/wesl.toml",
            ".bulin/uniforms/package.wesl",
            SETTINGS,
            "wesl.toml",
        ]
    );
    driver.scan(&a, 1);

    driver.open(&b);
    assert_eq!(driver.pump(), [SETTINGS], "leaving a writes its settings");
    driver.settings(b.path());
    assert_eq!(driver.app.sessions, 2);
    driver.update(Message::Folder(folder::Message::Wrote {
        session: 1,
        path: path("main.wesl"),
        text: "late".to_owned(),
        expect: Expect::Anything,
        result: Ok(vec![changed("main.wesl", "late")]),
    }));
    let Mode::Folder(state) = &driver.app.mode else {
        panic!("b is open");
    };
    assert!(state.in_flight().is_some(), "b's writes are untouched");
    driver.scan(&a, 1);
    assert_eq!(driver.content(), "", "a's scan is dropped");

    driver.pump();
    driver.scan(&b, 2);
    assert_eq!(driver.content(), MAIN);
}

#[test]
fn close_folder_and_open_project_wait_for_the_queue() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.open(&dir);

    driver.update(Message::Menu(menu::Message::CloseFolder));
    assert!(driver.app.draining.is_some());
    assert!(driver.is_folder());
    driver.update(Message::Menu(menu::Message::OpenFolder));
    assert_eq!(driver.app.notice.as_deref(), Some(DRAINING));
    assert!(!driver.app.opener.is_busy());
    driver.app.notice = None;
    driver.update(Message::Menu(menu::Message::OpenProject));
    assert_eq!(driver.app.notice.as_deref(), Some(DRAINING));

    driver.pump();
    assert!(!driver.is_folder());
    assert!(driver.app.draining.is_none());
    assert_eq!(driver.content(), Project::untitled().shader);

    driver.enter(&dir);
    let json = include_str!("../../assets/test_project.bulin");
    let removed = vec![Change::Removed(path(".bulin/bulin/package.wesl"))];
    driver.changes(removed);
    driver.update(Message::Opener(folder::opener::Message::ProjectPicked(Ok(
        (
            file::Name::from("/projects/test.bulin"),
            Arc::new(json.to_owned()),
        ),
    ))));
    assert!(
        driver.is_folder(),
        "the regenerated files are still being written"
    );
    driver.pump();
    assert!(matches!(&driver.app.mode, Mode::Project(state) if state.file().is_some()));
    assert_eq!(driver.content(), Project::from_json(json).unwrap().shader);
}

#[test]
fn open_folder_a_twice_rescans_and_opens_main() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);

    driver.open(&dir);
    driver.pump();
    driver.settings(dir.path());
    assert_eq!(driver.app.sessions, 2);
    assert_eq!(driver.content(), "");

    driver.scan(&dir, 1);
    assert_eq!(driver.content(), "", "the first opening's scan is dropped");
    driver.pump();
    driver.scan(&dir, 2);
    assert_eq!(driver.content(), MAIN);
    assert_eq!(driver.app.viewer.error(), None);
}

#[test]
fn results_of_a_closed_folder_never_reach_a_later_opening() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    driver.update(Message::Menu(menu::Message::CloseFolder));
    driver.pump();
    assert!(!driver.is_folder());
    driver.scan(&dir, 1);
    assert_eq!(driver.content(), Project::untitled().shader);

    driver.update(Message::Opener(folder::opener::Message::FolderPicked(
        Some(dir.path().to_owned()),
    )));
    driver.update(Message::FolderSettings {
        session: 1,
        handle: folder::Handle::new(dir.path().to_owned()),
        result: Err(folder::Error::Missing),
    });
    assert!(
        !driver.is_folder(),
        "the first opening's settings are dropped"
    );
    assert!(driver.app.opening_folder);

    driver.settings(dir.path());
    assert!(driver.is_folder());
    driver.pump();
    driver.scan(&dir, 1);
    assert_eq!(driver.content(), "", "the first opening's scan is dropped");
    driver.scan(&dir, 2);
    assert_eq!(driver.content(), MAIN);
}

#[test]
fn a_rescan_after_deletions_removes_them_from_the_mirror() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    assert_eq!(driver.app.viewer.error(), None);

    fs::remove_file(dir.path().join("lib.wesl")).unwrap();
    driver.scan(&dir, driver.app.sessions);

    let error = driver
        .app
        .viewer
        .error()
        .expect("main can't import lib any more");
    assert!(error.contains("lib"), "{error}");
}

#[test]
fn bulin_dir_removed_while_open_is_regenerated_and_saves_succeed() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);

    fs::remove_dir_all(dir.path().join(".bulin")).unwrap();
    let removed = crate::core::folder::generated("")
        .into_iter()
        .map(|(path, _)| Change::Removed(path))
        .collect();
    driver.changes(removed);
    driver.pump();
    for (file, _) in crate::core::folder::generated("") {
        assert!(dir.path().join(file.as_str()).exists(), "{file} is back");
    }
    assert!(dir.path().join(SETTINGS).exists());

    driver.type_text("// saved\n");
    driver.save();
    driver.pump();
    assert_eq!(
        fs::read_to_string(dir.path().join("main.wesl")).unwrap(),
        format!("// saved\n{MAIN}")
    );
    assert!(!driver.document().is_dirty());
}

/// What the folder's write in flight writes, with what it expects.
fn in_flight(driver: &Driver) -> Option<folder::Write> {
    let Mode::Folder(state) = &driver.app.mode else {
        return None;
    };
    match state.in_flight()? {
        folder::Op::Write(write) => Some(write.clone()),
        folder::Op::CreateDir { .. } | folder::Op::Rename { .. } | folder::Op::Remove { .. } => {
            None
        }
    }
}

/// A project saved in a file of `dir`, whose shader has unsaved changes.
fn dirty_project(driver: &mut Driver, dir: &TempDir) -> std::path::PathBuf {
    let file = dir.path().join("project.bulin");
    driver.app.mode = Mode::Project(project::State::new(
        Some(file::Name::from(file.to_str().unwrap())),
        driver.content(),
    ));
    driver.type_text("// edited\n");
    file
}

#[test]
fn project_text_edit_asks_and_save_writes_the_project() {
    let dir = tempfile::tempdir().unwrap();
    let mut driver = Driver::new();
    let file = dirty_project(&mut driver, &dir);
    let edited = driver.content();
    assert!(driver.app.is_dirty());

    driver.update(Message::Menu(menu::Message::NewProject));
    assert!(matches!(
        driver.app.prompt,
        Some(Prompt::Unsaved {
            then: Pending::NewProject,
            ..
        })
    ));
    assert_eq!(driver.content(), edited);

    driver.answer(Answer::Save);
    assert!(matches!(
        driver.app.draining,
        Some(Drain {
            step: Step::Project,
            ..
        })
    ));
    for message in driver.outputs() {
        driver.update(message);
    }

    let saved = Project::from_json(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(saved.shader, edited);
    assert_eq!(driver.content(), Project::untitled().shader);
    assert!(matches!(&driver.app.mode, Mode::Project(state) if state.file().is_none()));
    assert!(driver.app.prompt.is_none());
    assert!(driver.app.draining.is_none());
    assert!(!driver.app.is_dirty());
}

/// Opens the project file `json`, as picking it does.
fn open_project(driver: &mut Driver, json: String) {
    driver.update(Message::Opener(folder::opener::Message::ProjectPicked(Ok(
        (file::Name::from("/projects/test.bulin"), Arc::new(json)),
    ))));
}

#[test]
fn what_was_typed_while_a_project_was_saved_is_unsaved() {
    let dir = tempfile::tempdir().unwrap();
    let mut driver = Driver::new();
    let file = dirty_project(&mut driver, &dir);
    let saved = driver.content();

    driver.update(Message::Menu(menu::Message::SaveProject));
    let outputs = driver.outputs();
    driver.type_text("// more\n");
    for message in outputs {
        driver.update(message);
    }

    let project = Project::from_json(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(project.shader, saved);
    assert!(driver.app.is_dirty());

    for _ in "// more\n".chars() {
        driver.edit(document::Message::Editor(matcha_iced::Event::Editor(
            matcha_iced::Action::Backspace,
        )));
    }
    assert_eq!(driver.content(), saved);
    assert!(!driver.app.is_dirty(), "the text is the saved one again");
}

#[test]
fn a_uniform_edited_while_a_project_was_saved_is_unsaved() {
    let dir = tempfile::tempdir().unwrap();
    let mut driver = Driver::new();
    let mut uniforms = Uniforms::default();
    uniforms.add("radius", Type::Float(0.5)).unwrap();
    open_project(&mut driver, Project::new("", uniforms, None).to_json());
    let _ = dirty_project(&mut driver, &dir);

    driver.update(Message::Menu(menu::Message::SaveProject));
    let outputs = driver.outputs();
    driver.update(Message::Uniforms(uniforms::Message::set(
        "radius",
        Type::Float(0.7),
    )));
    for message in outputs {
        driver.update(message);
    }
    assert!(driver.app.is_dirty());

    driver.update(Message::Menu(menu::Message::SaveProject));
    for message in driver.outputs() {
        driver.update(message);
    }
    assert!(!driver.app.is_dirty());
}

#[test]
fn editing_the_uniforms_or_the_clock_is_unsaved_and_ticking_is_not() {
    let mut uniforms = Uniforms::default();
    uniforms.add("radius", Type::Float(0.5)).unwrap();
    let clock = core::Clock::started();
    let json = Project::new("a\r\nb", uniforms, Some(clock)).to_json();
    let set = |value| uniforms::Message::set("radius", Type::Float(value));

    let mut driver = Driver::new();
    open_project(&mut driver, json.clone());
    let start = Instant::now();
    for seconds in 0..3 {
        let now = start + Duration::from_secs(seconds);
        driver.update(Message::Uniforms(uniforms::Message::tick(now)));
    }
    assert_eq!(driver.app.uniforms.time(), Some(2.0));
    assert!(!driver.app.is_dirty());

    for edits in [
        vec![set(0.7)],
        vec![set(0.7), set(0.5)],
        vec![uniforms::Message::Remove("radius".to_owned())],
        vec![uniforms::Message::RemoveTime],
        vec![uniforms::Message::toggle_clock()],
        vec![uniforms::Message::reset_clock()],
    ] {
        let mut driver = Driver::new();
        open_project(&mut driver, json.clone());
        let name = format!("{edits:?}");
        assert!(!driver.app.is_dirty(), "{name}");
        for edit in edits {
            driver.update(Message::Uniforms(edit));
        }
        assert!(driver.app.is_dirty(), "{name}");
    }
}

#[test]
fn a_project_save_that_fails_says_why_and_stays_unsaved() {
    let dir = tempfile::tempdir().unwrap();
    let mut driver = Driver::new();
    let file = dirty_project(&mut driver, &dir);
    fs::create_dir(&file).unwrap();

    driver.update(Message::CloseRequested);
    driver.answer(Answer::Save);
    for message in driver.outputs() {
        driver.update(message);
    }

    assert!(!driver.exits());
    assert!(driver.app.draining.is_none());
    assert!(driver.app.is_dirty());
    assert!(
        driver
            .app
            .notice
            .as_deref()
            .is_some_and(|notice| notice.starts_with("Could not save the project: "))
    );
}

#[test]
fn closing_the_dialog_of_a_project_save_says_nothing_and_stays_unsaved() {
    let mut driver = Driver::new();
    driver.type_text("// edited\n");

    driver.update(Message::CloseRequested);
    driver.answer(Answer::Save);
    driver.update(Message::Project(project::Message::Saved(Err(
        file::Error::DialogClosed,
    ))));

    assert!(!driver.exits());
    assert!(driver.app.draining.is_none());
    assert!(driver.app.is_dirty());
    assert_eq!(driver.app.notice, None);
    assert!(driver.app.busy().is_none());
}

#[test]
fn a_project_being_saved_refuses_file_actions_silently() {
    let mut driver = Driver::new();
    driver.type_text("// edited\n");
    driver.update(Message::Menu(menu::Message::SaveProject));

    for action in FILE_ACTIONS.into_iter().chain([
        menu::Message::SaveProject,
        menu::Message::SaveProjectAs,
        menu::Message::NewProject,
        menu::Message::OpenProject,
        menu::Message::OpenFolder,
    ]) {
        driver.update(Message::Menu(action.clone()));
        assert_eq!(driver.task.units(), 1, "{action:?} only returns focus");
        assert!(driver.app.prompt.is_none(), "{action:?}");
        assert_eq!(driver.app.notice, None, "{action:?}");
    }
    driver.update(Message::CloseRequested);
    assert!(driver.app.prompt.is_none());
}

/// Opens `text` as the file `dir/shader.wesl`, makes the project hold what the editor does, and
/// then types, so only the file has unsaved changes.
fn dirty_file(driver: &mut Driver, dir: &TempDir) -> std::path::PathBuf {
    let file = dir.path().join("shader.wesl");
    fs::write(&file, LIB).unwrap();
    driver.update(Message::Documents(documents::Message::FileOpened(Ok((
        file::Name::from(file.to_str().unwrap()),
        Arc::new(LIB.to_owned()),
    )))));
    driver.type_text("// edited\n");
    driver.app.mode = Mode::Project(project::State::new(None, driver.content()));
    assert_eq!(driver.app.documents.unsaved().len(), 1);
    assert!(matches!(&driver.app.mode, Mode::Project(state) if !state.is_dirty()));
    file
}

#[test]
fn quit_with_a_dirty_file_and_a_clean_project_saves_the_file_and_exits() {
    let dir = tempfile::tempdir().unwrap();
    let mut driver = Driver::new();
    let file = dirty_file(&mut driver, &dir);

    driver.update(Message::CloseRequested);
    assert!(matches!(
        driver.app.prompt,
        Some(Prompt::Unsaved {
            then: Pending::Quit,
            ..
        })
    ));
    assert!(!driver.exits());

    driver.answer(Answer::Save);
    let outputs = driver.outputs();
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        format!("// edited\n{LIB}")
    );
    for message in outputs {
        driver.update(message);
    }

    assert!(driver.exits());
    assert!(driver.app.draining.is_none());
    assert!(driver.app.prompt.is_none());
}

#[test]
fn a_failed_save_cancels_and_clears_draining() {
    let dir = tempfile::tempdir().unwrap();
    let mut driver = Driver::new();
    let _ = dirty_file(&mut driver, &dir);

    driver.update(Message::CloseRequested);
    driver.answer(Answer::Save);
    assert!(driver.app.draining.is_some());
    let error = file::Error::Io(Arc::new(std::io::Error::other("disk on fire")));
    driver.edit(document::Message::FileSaved(Err(error)));

    assert!(!driver.exits());
    assert!(driver.app.draining.is_none());
    assert!(driver.app.prompt.is_none());
    assert!(driver.app.is_dirty());
}

/// Refuses the folder's write in flight, as storage does where bulin may not write.
fn refuse(driver: &mut Driver) {
    let write = in_flight(driver).unwrap();
    driver.update(Message::Folder(folder::Message::Wrote {
        session: driver.app.sessions,
        path: write.path,
        text: write.text,
        expect: write.expect,
        result: Err(folder::Error::Denied("read-only".to_owned())),
    }));
}

/// Quits with unsaved changes to `file` of a folder that already refused one of bulin's own
/// writes, answers Save, and has that save refused too.
fn quit_with_a_refused_save(file: &str) {
    let dir = folder();
    fs::create_dir(dir.path().join("target")).unwrap();
    fs::write(dir.path().join("target/built.wesl"), OTHER).unwrap();
    let mut driver = Driver::new();
    driver.enter(&dir);
    driver.explore(explorer::Message::Open(path(file)));
    for message in driver.outputs() {
        driver.update(message);
    }
    assert!(is_at(&driver, file));

    driver.explore(explorer::Message::SetMain(path("lib.wesl")));
    refuse(&mut driver);
    assert!(driver.app.notice.take().is_some());
    assert!(in_flight(&driver).is_none());

    driver.type_text("// edited\n");
    driver.update(Message::CloseRequested);
    driver.answer(Answer::Save);
    assert!(driver.app.draining.is_some());
    assert_eq!(in_flight(&driver).unwrap().path, path(file));
    refuse(&mut driver);

    assert!(!driver.exits(), "the document is still unsaved");
    assert_eq!(
        driver.app.notice,
        Some(format!(
            "Could not save {file}: bulin may not write there (read-only)"
        ))
    );
    assert!(driver.app.draining.is_none());
    assert!(driver.app.is_dirty());

    driver.update(Message::CloseRequested);
    driver.answer(Answer::Discard);
    assert!(driver.exits(), "giving the changes up still leaves");
}

#[test]
fn a_save_refused_after_another_refusal_cancels_quit() {
    quit_with_a_refused_save("main.wesl");
}

#[test]
fn a_refused_save_in_a_skipped_directory_cancels_quit() {
    quit_with_a_refused_save("target/built.wesl");
}

#[test]
fn a_conflict_on_the_open_manifest_cancels_quit_and_asks() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    driver.explore(explorer::Message::Open(path("wesl.toml")));
    assert!(is_at(&driver, "wesl.toml"));
    driver.type_text("# edited\n");
    fs::write(dir.path().join("wesl.toml"), "# theirs\n").unwrap();

    driver.update(Message::CloseRequested);
    driver.answer(Answer::Save);
    driver.pump();

    assert!(!driver.exits(), "the document is still unsaved");
    assert!(matches!(
        &driver.app.prompt,
        Some(Prompt::Conflict { path: asked, deleted: false }) if *asked == path("wesl.toml")
    ));
    assert!(driver.app.draining.is_none());
    assert!(driver.app.is_dirty());
    assert_eq!(
        fs::read_to_string(dir.path().join("wesl.toml")).unwrap(),
        "# theirs\n"
    );
}

#[test]
fn recreating_a_deleted_manifest_asks_when_one_appeared() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    driver.explore(explorer::Message::Open(path("wesl.toml")));
    driver.changes(vec![Change::Removed(path("wesl.toml"))]);
    driver.answer(Answer::KeepMine);
    fs::write(dir.path().join("wesl.toml"), "# theirs\n").unwrap();

    // The write looks like the one bulin makes on opening a folder.
    driver.save();
    let write = in_flight(&driver).unwrap();
    assert_eq!(write.expect, Expect::Missing);
    assert_eq!(write.text, crate::core::folder::root_manifest());
    driver.pump();

    assert!(matches!(
        driver.app.prompt,
        Some(Prompt::Conflict { deleted: false, .. })
    ));
    assert!(driver.app.is_dirty());
}

#[test]
fn a_folder_with_its_own_manifest_opens_silently() {
    let dir = folder();
    let manifest = format!("# mine\n{}", crate::core::folder::root_manifest());
    fs::write(dir.path().join("wesl.toml"), &manifest).unwrap();
    let mut driver = Driver::new();

    driver.enter(&dir);

    assert_eq!(driver.app.notice, None);
    assert!(driver.app.prompt.is_none());
    assert_eq!(
        fs::read_to_string(dir.path().join("wesl.toml")).unwrap(),
        manifest
    );
}

#[test]
fn a_read_only_folder_tells_once_and_can_be_left() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.open(&dir);

    refuse(&mut driver);
    let notice = driver.app.notice.take().unwrap();
    assert!(
        notice.starts_with("bulin may not write to this folder (read-only)"),
        "{notice}"
    );

    driver.update(Message::CloseRequested);
    assert!(!driver.exits(), "the opening writes are still queued");
    while in_flight(&driver).is_some() {
        refuse(&mut driver);
    }
    assert_eq!(driver.app.notice, None);
    assert!(driver.exits());
}

#[test]
fn settings_refused_on_leaving_cancel_only_the_first_quit() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);

    driver.update(Message::CloseRequested);
    assert_eq!(in_flight(&driver).unwrap().path, path(SETTINGS));
    refuse(&mut driver);
    assert!(!driver.exits());
    assert!(driver.app.notice.is_some());
    assert!(driver.app.draining.is_none());

    driver.update(Message::CloseRequested);
    assert!(driver.exits());
}

#[test]
fn unreadable_folder_settings_stay_as_they_are() {
    let dir = folder();
    let settings = dir.path().join(SETTINGS);
    let unreadable = b"\xff\xfe not UTF-8";
    fs::write(&settings, unreadable).unwrap();
    let mut driver = Driver::new();

    driver.enter(&dir);
    driver.update(Message::CloseRequested);
    driver.pump();

    assert!(driver.exits());
    assert_eq!(fs::read(&settings).unwrap(), unreadable);
    let notice = driver.app.notice.as_deref().unwrap();
    assert!(notice.contains("bulin keeps it as it is"), "{notice}");
}

#[test]
fn a_refused_save_doesnt_stop_bulins_own_files() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    driver.type_text("// edited\n");
    driver.save();
    refuse(&mut driver);

    driver.explore(explorer::Message::SetMain(path("lib.wesl")));

    assert_eq!(in_flight(&driver).unwrap().path, path(SETTINGS));
}

#[test]
fn every_refused_creation_is_reported() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);

    for file in ["a.wesl", "b.wesl"] {
        driver.explore(explorer::Message::NewFile(None));
        driver.explore(explorer::Message::Edited(file.to_owned()));
        driver.explore(explorer::Message::Submit);
        refuse(&mut driver);
        let notice = driver.app.notice.take().unwrap();
        assert!(
            notice.starts_with(&format!("Could not save {file}: ")),
            "{notice}"
        );
    }
}

#[test]
fn a_refused_overwrite_is_reported() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    driver.explore(explorer::Message::SetMain(path("lib.wesl")));
    refuse(&mut driver);
    driver.app.notice = None;
    fs::write(dir.path().join("main.wesl"), "// theirs\n").unwrap();
    driver.type_text("// edited\n");
    driver.save();
    driver.pump();

    driver.answer(Answer::Overwrite);
    refuse(&mut driver);

    let notice = driver.app.notice.as_deref().unwrap();
    assert!(notice.starts_with("Could not save main.wesl: "), "{notice}");
    assert!(driver.app.is_dirty());
}

#[test]
fn a_failed_explorer_op_cancels_quit() {
    type Operation = fn(&mut Driver);
    let operations: [(Operation, &str); 3] = [
        (
            |driver| {
                driver.explore(explorer::Message::NewFolder(None));
                driver.explore(explorer::Message::Edited("shaders".to_owned()));
                driver.explore(explorer::Message::Submit);
            },
            "Could not create shaders: ",
        ),
        (
            |driver| rename(driver, "other.wesl", "moved.wesl"),
            "Could not rename other.wesl: ",
        ),
        (
            |driver| delete(driver, "other.wesl", Answer::Delete),
            "Could not delete other.wesl: ",
        ),
    ];

    for (operation, reason) in operations {
        let dir = folder();
        let mut driver = Driver::new();
        driver.enter(&dir);
        fs::create_dir(dir.path().join("shaders")).unwrap();
        fs::remove_file(dir.path().join("other.wesl")).unwrap();

        operation(&mut driver);
        driver.update(Message::CloseRequested);
        assert!(driver.app.draining.is_some(), "{reason}");
        driver.pump();

        assert!(!driver.exits(), "{reason}");
        let notice = driver.app.notice.as_deref().unwrap();
        assert!(notice.starts_with(reason), "{notice}");
        assert!(driver.app.draining.is_none(), "{reason}");
    }
}

#[test]
fn a_failure_outside_the_queue_doesnt_cancel_quit() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);

    driver.update(Message::CloseRequested);
    driver.update(Message::Folder(folder::Message::Listed {
        session: driver.app.sessions,
        dir: None,
        result: Err(folder::Error::Io("disk on fire".to_owned())),
    }));
    assert_eq!(
        driver.app.notice.as_deref(),
        Some("Could not list the folder: disk on fire")
    );

    assert_eq!(driver.pump(), [SETTINGS]);
    assert!(driver.exits());
}

#[test]
fn a_save_in_a_gone_folder_cancels_quit() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    driver.type_text("// edited\n");
    driver.update(Message::Folder(folder::Message::Watched(
        driver.app.sessions,
        folder::Watched::Gone,
    )));

    driver.update(Message::CloseRequested);
    driver.answer(Answer::Save);

    assert!(!driver.exits());
    assert_eq!(
        driver.app.notice.as_deref(),
        Some("main.wesl can't be saved: the folder is gone.")
    );
    assert!(driver.app.draining.is_none());
    assert!(driver.app.is_dirty());
}

#[test]
fn quit_in_a_clean_folder_writes_settings_and_waits() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);

    driver.update(Message::CloseRequested);
    assert!(driver.app.prompt.is_none());
    assert!(!driver.exits());
    assert!(matches!(
        driver.app.draining,
        Some(Drain {
            then: Pending::Quit,
            step: Step::Queue
        })
    ));
    assert_eq!(in_flight(&driver).unwrap().path, path(SETTINGS));

    assert_eq!(driver.pump(), [SETTINGS]);
    assert!(driver.exits());
}

/// A way to ask for something that waits for an answer, and whether it has happened.
struct Case {
    name: &'static str,
    trigger: fn(&mut Driver, &TempDir),
    happened: fn(&mut Driver) -> bool,
}

fn pick_folder(driver: &mut Driver, next: &TempDir) {
    driver.update(Message::Opener(folder::opener::Message::FolderPicked(
        Some(next.path().to_owned()),
    )));
}

fn pick_project(driver: &mut Driver, _: &TempDir) {
    let json = include_str!("../../assets/test_project.bulin");
    driver.update(Message::Opener(folder::opener::Message::ProjectPicked(Ok(
        (
            file::Name::from("/projects/test.bulin"),
            Arc::new(json.to_owned()),
        ),
    ))));
}

fn opened_project(driver: &mut Driver) -> bool {
    let json = include_str!("../../assets/test_project.bulin");
    matches!(&driver.app.mode, Mode::Project(state) if state.file().is_some())
        && driver.content() == Project::from_json(json).unwrap().shader
}

/// Whether the app is reading the settings of a folder it opens.
fn opening_folder(driver: &mut Driver) -> bool {
    driver.app.opening_folder
}

#[test]
fn each_prompt_with_each_continuation_in_a_project() {
    let cases = [
        Case {
            name: "new project",
            trigger: |driver, _| driver.update(Message::Menu(menu::Message::NewProject)),
            happened: |driver| {
                matches!(&driver.app.mode, Mode::Project(state) if state.file().is_none())
                    && driver.content() == Project::untitled().shader
            },
        },
        Case {
            name: "quit",
            trigger: |driver, _| driver.update(Message::CloseRequested),
            happened: Driver::exits,
        },
        Case {
            name: "open folder",
            trigger: pick_folder,
            happened: opening_folder,
        },
        Case {
            name: "open project",
            trigger: pick_project,
            happened: opened_project,
        },
    ];

    for case in cases {
        for answer in [Answer::Save, Answer::Discard, Answer::Cancel] {
            let (dir, next) = (tempfile::tempdir().unwrap(), folder());
            let mut driver = Driver::new();
            let file = dirty_project(&mut driver, &dir);
            let edited = driver.content();
            let name = format!("{} after {answer:?}", case.name);

            (case.trigger)(&mut driver, &next);
            assert!(
                matches!(driver.app.prompt, Some(Prompt::Unsaved { .. })),
                "{name}"
            );
            assert!(!(case.happened)(&mut driver), "{name} waits for the answer");

            driver.answer(answer);
            if answer == Answer::Save {
                for message in driver.outputs() {
                    driver.update(message);
                }
                let saved = Project::from_json(&fs::read_to_string(&file).unwrap()).unwrap();
                assert_eq!(saved.shader, edited, "{name}");
            }
            assert!(driver.app.prompt.is_none(), "{name}");
            assert!(driver.app.draining.is_none(), "{name}");
            if answer == Answer::Cancel {
                assert!(!(case.happened)(&mut driver), "{name}");
                assert_eq!(driver.content(), edited, "{name}");
            } else {
                assert!((case.happened)(&mut driver), "{name}");
            }
        }
    }
}

#[test]
fn each_prompt_with_each_continuation_in_a_folder() {
    let cases = [
        Case {
            name: "close folder",
            trigger: |driver, _| driver.update(Message::Menu(menu::Message::CloseFolder)),
            happened: |driver| !driver.is_folder(),
        },
        Case {
            name: "open folder",
            trigger: pick_folder,
            happened: opening_folder,
        },
        Case {
            name: "open project",
            trigger: pick_project,
            happened: opened_project,
        },
        Case {
            name: "quit",
            trigger: |driver, _| driver.update(Message::CloseRequested),
            happened: Driver::exits,
        },
    ];

    for case in cases {
        for answer in [Answer::Save, Answer::Discard, Answer::Cancel] {
            let (dir, next) = (folder(), folder());
            let mut driver = Driver::new();
            driver.enter(&dir);
            driver.type_text("// edited\n");
            let name = format!("{} after {answer:?}", case.name);

            (case.trigger)(&mut driver, &next);
            assert!(
                matches!(driver.app.prompt, Some(Prompt::Unsaved { .. })),
                "{name}"
            );
            assert!(!(case.happened)(&mut driver), "{name} waits for the answer");

            driver.answer(answer);
            driver.pump();
            assert!(driver.app.prompt.is_none(), "{name}");
            assert!(driver.app.draining.is_none(), "{name}");
            let disk = fs::read_to_string(dir.path().join("main.wesl")).unwrap();
            match answer {
                Answer::Save => {
                    assert_eq!(disk, format!("// edited\n{MAIN}"), "{name}");
                    assert!((case.happened)(&mut driver), "{name}");
                }
                Answer::Discard => {
                    assert_eq!(disk, MAIN, "{name}");
                    assert!((case.happened)(&mut driver), "{name}");
                }
                Answer::Cancel => {
                    assert_eq!(disk, MAIN, "{name}");
                    assert!(!(case.happened)(&mut driver), "{name}");
                    assert!(driver.document().is_dirty(), "{name}");
                }
                Answer::Reload | Answer::KeepMine | Answer::Overwrite | Answer::Delete => {
                    unreachable!()
                }
            }
        }
    }
}

#[test]
fn a_disk_change_during_a_prompt_is_rechecked_on_close() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    driver.type_text("// edited\n");
    let edited = driver.content();

    driver.update(Message::Menu(menu::Message::CloseFolder));
    driver.changes(vec![changed("main.wesl", "// theirs\n")]);
    assert_eq!(driver.content(), edited);
    assert_eq!(driver.document().base(), Some(MAIN));
    assert!(matches!(driver.app.prompt, Some(Prompt::Unsaved { .. })));

    driver.answer(Answer::Cancel);
    assert!(matches!(
        driver.app.prompt,
        Some(Prompt::ChangedOnDisk { deleted: false, .. })
    ));
    driver.changes(vec![changed("main.wesl", "// newest\n")]);
    assert_eq!(driver.content(), edited);

    driver.answer(Answer::Reload);
    assert_eq!(driver.content(), "// newest\n");
    assert!(!driver.document().is_dirty());
    assert!(driver.app.prompt.is_none());
    assert!(driver.is_folder());
}

#[test]
fn keep_mine_makes_the_next_save_overwrite() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    driver.type_text("// edited\n");
    let edited = driver.content();

    fs::write(dir.path().join("main.wesl"), "// theirs\n").unwrap();
    driver.changes(vec![changed("main.wesl", "// theirs\n")]);
    driver.answer(Answer::KeepMine);
    assert!(driver.app.prompt.is_none());
    assert_eq!(driver.content(), edited);

    driver.save();
    driver.pump();
    assert_eq!(
        fs::read_to_string(dir.path().join("main.wesl")).unwrap(),
        edited
    );
    assert!(driver.app.prompt.is_none());
    assert!(!driver.document().is_dirty());
}

#[test]
fn a_conflict_during_another_prompt_raises_nothing() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    driver.type_text("// edited\n");
    driver.save();
    let write = in_flight(&driver).unwrap();

    driver.update(Message::Menu(menu::Message::CloseFolder));
    driver.update(Message::Folder(folder::Message::Wrote {
        session: driver.app.sessions,
        path: write.path,
        text: write.text,
        expect: write.expect,
        result: Err(folder::Error::Conflict {
            disk: Some("// theirs\n".to_owned()),
        }),
    }));

    assert!(matches!(
        driver.app.prompt,
        Some(Prompt::Unsaved {
            then: Pending::CloseFolder,
            ..
        })
    ));
    assert!(driver.document().is_dirty());
    assert_eq!(driver.document().base(), Some(MAIN));

    driver.answer(Answer::Cancel);
    assert!(matches!(
        driver.app.prompt,
        Some(Prompt::ChangedOnDisk { deleted: false, .. })
    ));
}

#[test]
fn overwrite_writes_the_current_editor_text() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    fs::write(dir.path().join("main.wesl"), "// theirs\n").unwrap();
    driver.type_text("// edited\n");
    driver.save();
    driver.pump();
    assert!(matches!(
        driver.app.prompt,
        Some(Prompt::Conflict { deleted: false, .. })
    ));

    driver.type_text("// more\n");
    driver.answer(Answer::Overwrite);
    let write = in_flight(&driver).unwrap();
    assert_eq!(write.text, driver.content());
    assert_eq!(write.text, format!("// edited\n// more\n{MAIN}"));
    assert_eq!(write.expect, crate::core::folder::Expect::Anything);

    driver.pump();
    assert_eq!(
        fs::read_to_string(dir.path().join("main.wesl")).unwrap(),
        write.text
    );
    assert!(!driver.document().is_dirty());
    assert!(driver.app.prompt.is_none());
}

#[test]
fn after_a_delete_the_next_save_expects_missing() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);

    fs::remove_file(dir.path().join("main.wesl")).unwrap();
    driver.changes(vec![Change::Removed(path("main.wesl"))]);
    assert!(matches!(
        driver.app.prompt,
        Some(Prompt::ChangedOnDisk { deleted: true, .. })
    ));
    driver.answer(Answer::KeepMine);
    assert!(driver.document().is_dirty());

    driver.save();
    assert_eq!(
        in_flight(&driver).unwrap().expect,
        crate::core::folder::Expect::Missing
    );
    driver.pump();
    assert_eq!(
        fs::read_to_string(dir.path().join("main.wesl")).unwrap(),
        MAIN
    );
    assert!(!driver.document().is_dirty());
}

#[test]
fn escape_cancels_a_prompt() {
    let dir = tempfile::tempdir().unwrap();
    let mut driver = Driver::new();
    let _ = dirty_project(&mut driver, &dir);
    let edited = driver.content();
    driver.update(Message::Menu(menu::Message::NewProject));
    assert!(driver.app.prompt.is_some());

    driver.update(Message::Escape);

    assert!(driver.app.prompt.is_none());
    assert_eq!(driver.content(), edited);
    assert!(driver.app.is_dirty());
}

#[test]
fn escape_answers_a_question_before_it_closes_a_modal() {
    let dir = tempfile::tempdir().unwrap();
    let mut driver = Driver::new();
    let _ = dirty_project(&mut driver, &dir);
    driver.update(Message::Menu(menu::Message::Settings));
    driver.update(Message::CloseRequested);
    assert!(driver.app.prompt.is_some());

    driver.update(Message::Escape);
    assert!(driver.app.prompt.is_none());
    assert!(matches!(driver.app.modal, Some(Modal::Settings(_))));
    assert_eq!(driver.task.units(), 0);

    driver.update(Message::Escape);
    assert!(driver.app.modal.is_none());
    assert_eq!(driver.task.units(), 1, "the editor gets focus back");

    driver.update(Message::Escape);
    assert_eq!(driver.task.units(), 0);
}

#[test]
fn a_prompt_refuses_other_file_actions() {
    let dir = tempfile::tempdir().unwrap();
    let mut driver = Driver::new();
    let _ = dirty_project(&mut driver, &dir);
    driver.update(Message::Menu(menu::Message::NewProject));

    driver.update(Message::CloseRequested);
    driver.update(Message::Menu(menu::Message::OpenFolder));
    driver.save();

    assert!(matches!(
        driver.app.prompt,
        Some(Prompt::Unsaved {
            then: Pending::NewProject,
            ..
        })
    ));
    assert!(!driver.app.opener.is_busy());
    assert!(!driver.app.documents.is_busy());
}

const FILE_ACTIONS: [menu::Message; 4] = [
    menu::Message::NewFile,
    menu::Message::OpenFile,
    menu::Message::SaveFile,
    menu::Message::SaveFileAs,
];

/// Shows the first `name` of the file `file`, whose text is `text`, as Go to Definition does.
fn show(driver: &mut Driver, file: &str, text: &str, name: &str) {
    let at = text.find(name).unwrap() as u32;
    let span = analyzer::Span::Bytes(at..at + name.len() as u32);
    let _ = driver
        .app
        .show(analyzer::Definition::File(path(file), span));
    // The tabs follow the documents after every message.
    driver.update(Message::DismissNotice);
}

#[test]
fn a_definition_opens_its_file_in_the_temporary_tab() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);

    show(&mut driver, "lib.wesl", LIB, "shade");
    assert_eq!(tabs(&driver), ["main.wesl", "lib.wesl"]);
    assert_eq!(driver.document().selected(), "shade");
    let id = driver.app.documents.active().unwrap().0;
    assert!(driver.app.documents.is_temporary(id));

    show(&mut driver, "other.wesl", OTHER, "unused");
    assert_eq!(tabs(&driver), ["main.wesl", "other.wesl"]);
    show(&mut driver, "main.wesl", MAIN, "mainBulin");
    assert_eq!(tabs(&driver), ["other.wesl", "main.wesl"], "it is open");
    assert_eq!(driver.document().selected(), "mainBulin");
}

/// The keys of going back, or forward.
fn turn_back(driver: &mut Driver, is_back: bool) {
    driver.update(Message::KeyPressed {
        key: Key::Character("-".into()),
        physical: key::Physical::Code(key::Code::Minus),
        modifiers: Modifiers::CTRL
            | if is_back {
                Modifiers::ALT
            } else {
                Modifiers::SHIFT
            },
    });
}

/// The name of the active document and the text after its cursor, up to the line's end.
fn cursor(driver: &Driver) -> (String, String) {
    let document = driver.document();
    let content = document.content();
    let rest = &content[document.cursor() as usize..];
    let line = rest.lines().next().unwrap_or_default();
    (document.name().to_owned(), line.to_owned())
}

#[test]
fn going_back_and_forward_crosses_files_and_opens_closed_ones() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    let place = |file: &str, line: &str| (file.to_owned(), line.to_owned());
    let main = place("main.wesl", "import package::lib::shade;");
    let lib = place("lib.wesl", "(uv: vec2<f32>) -> vec4<f32> {");
    let other = place("other.wesl", "() -> f32 {");
    show(&mut driver, "lib.wesl", LIB, "shade");
    // The temporary tab of the other file goes.
    show(&mut driver, "other.wesl", OTHER, "unused");
    assert_eq!(cursor(&driver), other);

    turn_back(&mut driver, true);
    assert_eq!(cursor(&driver), lib);
    turn_back(&mut driver, true);
    assert_eq!(cursor(&driver), main);
    turn_back(&mut driver, true);
    assert_eq!(cursor(&driver), main, "nothing before it");
    turn_back(&mut driver, false);
    assert_eq!(cursor(&driver), lib);

    driver.update(Message::Menu(menu::Message::GoForward));
    assert_eq!(cursor(&driver), other);
    assert!(!offered(&driver).contains(&"GoForward".to_owned()));
    driver.update(Message::Menu(menu::Message::GoBack));
    assert_eq!(cursor(&driver), lib);

    driver.update(Message::Menu(menu::Message::Settings));
    turn_back(&mut driver, true);
    assert_eq!(cursor(&driver), lib, "a modal is open");
}

#[test]
fn going_back_passes_a_file_that_is_gone() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    show(&mut driver, "lib.wesl", LIB, "shade");
    show(&mut driver, "other.wesl", OTHER, "unused");
    fs::remove_file(dir.path().join("lib.wesl")).unwrap();
    driver.changes(vec![Change::Removed(path("lib.wesl"))]);

    turn_back(&mut driver, true);
    let session = driver.app.sessions;
    driver.update(Message::Folder(folder::Message::Opened {
        session,
        path: path("lib.wesl"),
        result: Err(folder::Error::Missing),
    }));
    assert!(driver.app.notice.is_some());
    assert_eq!(driver.document().name(), "other.wesl");
    turn_back(&mut driver, true);

    assert_eq!(driver.document().name(), "main.wesl");
}

#[test]
fn another_folder_or_project_starts_without_places() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    show(&mut driver, "lib.wesl", LIB, "shade");
    assert!(driver.app.documents.leads(-1));

    let next = folder();
    driver.open(&next);
    // The folder writes its settings before it closes.
    driver.pump();
    driver.settings(next.path());
    driver.pump();
    driver.scan(&next, driver.app.sessions);

    assert_eq!(tabs(&driver), ["main.wesl"]);
    assert!(!driver.app.documents.leads(-1));
}

#[test]
fn a_definition_waits_for_its_file_to_be_read() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    let file = ".bulin/bulin/package.wesl";
    let text = core::program::BULIN_PACKAGE_SOURCE;

    show(&mut driver, file, text, "Pixel");
    assert_eq!(tabs(&driver), ["main.wesl"], "bulin's files are read first");
    driver.update(Message::Folder(folder::Message::Opened {
        session: driver.app.sessions,
        path: path(file),
        result: Ok(text.to_owned()),
    }));

    assert_eq!(tabs(&driver), ["main.wesl", "package.wesl"]);
    assert_eq!(driver.document().selected(), "Pixel");
}

#[test]
fn a_project_shows_what_bulin_generates_read_only() {
    let dir = tempfile::tempdir().unwrap();
    let mut driver = Driver::new();
    let (main, _) = driver.app.documents.active().unwrap();
    let uniforms = ".bulin/uniforms/package.wesl";

    show(&mut driver, uniforms, "", "");
    let before = driver.content();
    add_time(&mut driver);
    assert_ne!(driver.content(), before, "it follows the uniforms");
    assert!(!driver.document().is_dirty());

    show(
        &mut driver,
        ".bulin/bulin/package.wesl",
        core::program::BULIN_PACKAGE_SOURCE,
        "Pixel",
    );
    assert_eq!(tabs(&driver).len(), 2, "one temporary tab");
    assert_eq!(driver.document().selected(), "Pixel");
    driver.type_text("x");
    driver.update(Message::Save);
    driver.update(Message::Menu(menu::Message::SaveFileAs));
    assert_eq!(driver.content(), core::program::BULIN_PACKAGE_SOURCE);
    assert!(!driver.app.documents.is_busy(), "no dialog opened");
    assert!(driver.app.documents.unsaved().is_empty());
    let (generated, _) = driver.app.documents.active().unwrap();
    set_main(&mut driver, generated);
    assert!(driver.app.documents.is_main(main));

    // The untouched shader still gives way to the first file.
    let file = open_file(&mut driver, &dir, "a.wesl", OTHER);
    assert!(driver.app.documents.is_main(file));
}

#[test]
fn a_definition_found_behind_a_question_shows_nothing() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    driver.type_text("x");
    driver.update(Message::CloseRequested);
    assert!(driver.app.prompt.is_some());

    show(&mut driver, "lib.wesl", LIB, "shade");

    assert_eq!(tabs(&driver), ["main.wesl"]);
}

/// The names of the open tabs' documents, the active one last.
fn tabs(driver: &Driver) -> Vec<String> {
    let documents = &driver.app.documents;
    documents
        .tabs()
        .iter()
        .map(|id| documents.get(*id).unwrap().name().to_owned())
        .collect()
}

/// Opens `text` as the file `name` of `dir`, as picking it in the dialog does.
fn open_file(driver: &mut Driver, dir: &TempDir, name: &str, text: &str) -> documents::Id {
    let file = dir.path().join(name);
    fs::write(&file, text).unwrap();
    driver.update(Message::Documents(documents::Message::FileOpened(Ok((
        file::Name::from(file.to_str().unwrap()),
        Arc::new(text.to_owned()),
    )))));
    driver.app.documents.active().unwrap().0
}

fn close(driver: &mut Driver, id: documents::Id) {
    driver.update(Message::Layout(layout::Message::Closed(
        layout::Tab::Document(id),
    )));
}

fn set_main(driver: &mut Driver, id: documents::Id) {
    driver.update(Message::Layout(layout::Message::SetMain(id)));
}

#[test]
fn a_new_file_opens_beside_the_projects_shader() {
    let dir = tempfile::tempdir().unwrap();
    let mut driver = Driver::new();
    pick_project(&mut driver, &dir);
    let shader = driver.app.documents.shader();
    driver.app.viewer.fail("stale".to_owned());

    driver.update(Message::Menu(menu::Message::NewFile));

    assert!(driver.app.prompt.is_none());
    assert_eq!(driver.content(), crate::core::program::DEFAULT_SOURCE);
    assert_eq!(tabs(&driver), ["New file", "New file 2"]);
    assert_eq!(driver.app.documents.shader(), shader);
    assert_eq!(
        driver.app.viewer.error(),
        Some("stale"),
        "the preview keeps the project's shader"
    );
    driver.type_text("@");
    assert_eq!(driver.app.documents.shader(), shader);
    assert!(matches!(&driver.app.mode, Mode::Project(state) if !state.is_dirty()));
    assert!(driver.app.is_dirty(), "what was typed can be lost");
}

#[test]
fn a_file_opened_first_becomes_the_projects_shader() {
    let dir = tempfile::tempdir().unwrap();
    let mut driver = Driver::new();

    open_file(&mut driver, &dir, "first.wesl", LIB);
    assert_eq!(tabs(&driver), ["first.wesl"]);
    assert_eq!(driver.app.documents.shader(), LIB);

    open_file(&mut driver, &dir, "second.wesl", OTHER);
    assert_eq!(tabs(&driver), ["first.wesl", "second.wesl"]);
    assert_eq!(driver.app.documents.shader(), LIB);
    assert_eq!(driver.content(), OTHER);
}

#[test]
fn an_open_file_opens_only_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut driver = Driver::new();
    let first = open_file(&mut driver, &dir, "first.wesl", LIB);
    open_file(&mut driver, &dir, "second.wesl", OTHER);

    assert_eq!(open_file(&mut driver, &dir, "first.wesl", MAIN), first);
    assert_eq!(tabs(&driver), ["second.wesl", "first.wesl"]);
    assert_eq!(
        driver.content(),
        MAIN,
        "a clean document takes the new text"
    );

    driver.type_text("x");
    let typed = driver.content();
    assert_eq!(open_file(&mut driver, &dir, "first.wesl", LIB), first);
    assert_eq!(driver.content(), typed, "unsaved text stays");
}

#[test]
fn closing_the_main_tab_hides_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut driver = Driver::new();
    let _ = dirty_project(&mut driver, &dir);
    let shader = driver.content();
    let main = driver.app.documents.active().unwrap().0;

    close(&mut driver, main);
    assert!(driver.app.prompt.is_none(), "nothing is lost");
    assert!(tabs(&driver).is_empty());
    assert_eq!(driver.app.documents.shader(), shader);
    assert!(driver.app.is_dirty());

    driver.update(Message::Menu(menu::Message::ShowMain));
    assert_eq!(driver.content(), shader);
    assert!(driver.app.layout.is_shown(layout::Tab::Document(main)));
}

#[test]
fn set_as_main_changes_what_the_project_saves() {
    let dir = tempfile::tempdir().unwrap();
    let mut driver = Driver::new();
    let file = dirty_project(&mut driver, &dir);
    let former = driver.app.documents.active().unwrap().0;
    let edited = driver.content();
    let id = open_file(&mut driver, &dir, "other.wesl", LIB);
    assert!(
        !driver.app.documents.is_unsaved(former),
        "the project has it"
    );

    set_main(&mut driver, id);
    assert_eq!(driver.app.documents.shader(), LIB);
    assert!(driver.app.is_dirty());
    assert!(
        driver.app.documents.is_unsaved(former),
        "no project holds it any more"
    );

    driver.update(Message::Menu(menu::Message::SaveProject));
    for message in driver.outputs() {
        driver.update(message);
    }
    let saved = Project::from_json(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(saved.shader, LIB);
    assert_eq!(driver.app.documents.get(former).unwrap().content(), edited);
}

#[test]
fn a_hidden_shader_comes_back_when_another_becomes_main() {
    let dir = tempfile::tempdir().unwrap();
    for edited in [false, true] {
        let mut driver = Driver::new();
        let former = driver.app.documents.active().unwrap().0;
        driver.update(Message::Menu(menu::Message::NewFile));
        let next = driver.app.documents.active().unwrap().0;
        if edited {
            driver.app.documents.used(former);
            driver.type_text("// edited\n");
        }
        close(&mut driver, former);
        assert_eq!(tabs(&driver).len(), 1);

        set_main(&mut driver, next);

        assert_eq!(driver.app.documents.tabs().contains(&former), edited);
        assert_eq!(driver.app.documents.get(former).is_some(), edited);
    }
    drop(dir);
}

#[test]
fn closing_a_changed_tab_asks_about_that_file_only() {
    for answer in [Answer::Save, Answer::Discard, Answer::Cancel] {
        let dir = tempfile::tempdir().unwrap();
        let mut driver = Driver::new();
        let first = open_file(&mut driver, &dir, "first.wesl", LIB);
        driver.type_text("// 1\n");
        let second = open_file(&mut driver, &dir, "second.wesl", OTHER);
        driver.type_text("// 2\n");

        close(&mut driver, second);
        assert!(
            matches!(&driver.app.prompt, Some(Prompt::Unsaved { names, .. })
                if names.len() == 1 && names[0].ends_with("second.wesl")),
            "{answer:?}"
        );
        driver.answer(answer);
        for message in driver.outputs() {
            driver.update(message);
        }

        let disk = fs::read_to_string(dir.path().join("second.wesl")).unwrap();
        let is_open = driver.app.documents.get(second).is_some();
        match answer {
            Answer::Save => assert_eq!((disk, is_open), (format!("// 2\n{OTHER}"), false)),
            Answer::Discard => assert_eq!((disk.as_str(), is_open), (OTHER, false)),
            _ => assert_eq!((disk.as_str(), is_open), (OTHER, true)),
        }
        assert!(driver.app.documents.is_unsaved(first));
        assert!(driver.app.draining.is_none());
    }
}

#[test]
fn quitting_saves_every_changed_file_and_the_project() {
    let dir = tempfile::tempdir().unwrap();
    let mut driver = Driver::new();
    let project = dir.path().join("project.bulin");
    open_file(&mut driver, &dir, "first.wesl", LIB);
    driver.app.mode = Mode::Project(project::State::new(
        Some(file::Name::from(project.to_str().unwrap())),
        LIB.to_owned(),
    ));
    driver.type_text("// 1\n");
    open_file(&mut driver, &dir, "second.wesl", OTHER);
    driver.type_text("// 2\n");

    driver.update(Message::CloseRequested);
    assert!(matches!(&driver.app.prompt, Some(Prompt::Unsaved { names, .. }) if names.len() == 3));
    driver.answer(Answer::Save);
    let mut exits = false;
    for _ in 0..3 {
        for message in driver.outputs() {
            driver.update(message);
        }
        exits = driver.app.draining.is_none() && driver.exits();
        if exits {
            break;
        }
    }

    assert!(exits);
    let read = |name: &str| fs::read_to_string(dir.path().join(name)).unwrap();
    assert_eq!(read("first.wesl"), format!("// 1\n{LIB}"));
    assert_eq!(read("second.wesl"), format!("// 2\n{OTHER}"));
    let saved = Project::from_json(&read("project.bulin")).unwrap();
    assert_eq!(saved.shader, format!("// 1\n{LIB}"));
}

#[test]
fn a_save_that_fails_halfway_loses_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut driver = Driver::new();
    open_file(&mut driver, &dir, "first.wesl", LIB);
    driver.type_text("// 1\n");
    let second = open_file(&mut driver, &dir, "second.wesl", OTHER);
    driver.type_text("// 2\n");

    driver.update(Message::CloseRequested);
    driver.answer(Answer::Save);
    for message in driver.outputs() {
        driver.update(message);
    }
    let error = file::Error::Io(Arc::new(std::io::Error::other("disk on fire")));
    driver.update(Message::Documents(documents::Message::Document(
        second,
        document::Message::FileSaved(Err(error)),
    )));

    assert!(!driver.exits());
    assert!(driver.app.draining.is_none());
    assert_eq!(driver.app.documents.active().unwrap().0, second);
    assert!(driver.app.documents.failure().is_some());
    assert_eq!(driver.app.documents.unsaved(), [second]);
}

#[test]
fn leaving_a_folder_saves_every_changed_file() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    driver.type_text("// main\n");
    driver.explore(explorer::Message::Open(path("other.wesl")));
    assert!(driver.app.prompt.is_none(), "opening replaces nothing");
    driver.type_text("// other\n");
    assert_eq!(tabs(&driver), ["main.wesl", "other.wesl"]);

    driver.update(Message::Menu(menu::Message::CloseFolder));
    assert!(
        matches!(&driver.app.prompt, Some(Prompt::Unsaved { names, .. })
            if names[..] == ["main.wesl", "other.wesl"])
    );
    driver.answer(Answer::Save);
    driver.pump();

    assert!(!driver.is_folder());
    let read = |name: &str| fs::read_to_string(dir.path().join(name)).unwrap();
    assert_eq!(read("main.wesl"), format!("// main\n{MAIN}"));
    assert_eq!(read("other.wesl"), format!("// other\n{OTHER}"));
    assert_eq!(tabs(&driver), ["New file"]);
}

#[test]
fn changes_on_disk_are_asked_about_one_file_after_another() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    driver.type_text("x");
    driver.explore(explorer::Message::Open(path("other.wesl")));
    driver.type_text("x");
    driver.explore(explorer::Message::Open(path("lib.wesl")));

    driver.changes(vec![
        changed("main.wesl", "// main\n"),
        changed("other.wesl", "// other\n"),
        changed("lib.wesl", "// lib\n"),
    ]);

    let mut asked = Vec::new();
    while let Some(Prompt::ChangedOnDisk { path, .. }) = &driver.app.prompt {
        asked.push(path.to_string());
        driver.answer(Answer::Reload);
    }
    asked.sort();
    assert_eq!(asked, ["main.wesl", "other.wesl"]);
    let content = |file: &str| {
        let (_, document) = driver.app.documents.at(&path(file)).unwrap();
        document.content()
    };
    assert_eq!(content("main.wesl"), "// main\n");
    assert_eq!(content("other.wesl"), "// other\n");
    assert_eq!(content("lib.wesl"), "// lib\n");
    assert!(!driver.app.is_dirty());
}

#[test]
fn deleting_a_directory_closes_every_file_in_it() {
    let dir = folder();
    fs::create_dir(dir.path().join("lib")).unwrap();
    for file in ["lib/a.wesl", "lib/b.wesl"] {
        fs::write(dir.path().join(file), LIB).unwrap();
    }
    let mut driver = Driver::new();
    driver.enter(&dir);
    for file in ["lib/a.wesl", "lib/b.wesl"] {
        driver.changes(vec![changed(file, LIB)]);
        driver.explore(explorer::Message::Open(path(file)));
        // A second click, so the next file opens beside this one.
        driver.explore(explorer::Message::Open(path(file)));
    }
    rename(&mut driver, "lib", "shared");
    driver.pump();
    for file in ["shared/a.wesl", "shared/b.wesl"] {
        assert!(driver.app.documents.at(&path(file)).is_some(), "{file}");
    }

    delete(&mut driver, "shared", Answer::Delete);
    driver.pump();

    assert_eq!(tabs(&driver), ["main.wesl"]);
    assert!(driver.app.prompt.is_none());
}

#[test]
fn opening_and_saving_an_untitled_file_show_a_dialog_at_once() {
    for action in [
        menu::Message::OpenFile,
        menu::Message::SaveFile,
        menu::Message::SaveFileAs,
    ] {
        let mut driver = Driver::new();

        driver.update(Message::Menu(action.clone()));

        assert!(driver.app.prompt.is_none(), "{action:?}");
        assert!(driver.app.documents.is_busy(), "{action:?}");
    }
}

#[test]
fn save_writes_the_open_file_and_save_as_asks_where() {
    let dir = tempfile::tempdir().unwrap();
    let mut driver = Driver::new();
    let file = dirty_file(&mut driver, &dir);

    driver.save();
    for message in driver.outputs() {
        driver.update(message);
    }
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        format!("// edited\n{LIB}")
    );
    assert!(!driver.document().is_dirty());
    assert!(!driver.app.documents.is_busy());

    driver.type_text("// more\n");
    driver.update(Message::Menu(menu::Message::SaveFileAs));
    assert!(driver.app.documents.is_busy());
    assert!(driver.app.prompt.is_none(), "saving never asks");
}

#[test]
fn an_open_dialog_refuses_file_actions_silently() {
    let mut driver = Driver::new();
    driver.update(Message::Menu(menu::Message::OpenFile));
    driver.type_text("// edited\n");
    let edited = driver.content();

    for action in FILE_ACTIONS {
        driver.update(Message::Menu(action.clone()));
        assert_eq!(driver.task.units(), 1, "{action:?} only returns focus");
        assert!(driver.app.prompt.is_none(), "{action:?}");
        assert_eq!(driver.app.notice, None, "{action:?}");
        assert_eq!(driver.content(), edited, "{action:?}");
    }
    driver.save();
    assert_eq!(driver.task.units(), 0);
}

#[test]
fn a_question_refuses_file_actions_silently() {
    let dir = tempfile::tempdir().unwrap();
    let mut driver = Driver::new();
    let _ = dirty_project(&mut driver, &dir);
    let edited = driver.content();
    driver.update(Message::CloseRequested);

    for action in FILE_ACTIONS {
        driver.update(Message::Menu(action.clone()));
        assert!(
            matches!(
                driver.app.prompt,
                Some(Prompt::Unsaved {
                    then: Pending::Quit,
                    ..
                })
            ),
            "{action:?}"
        );
        assert_eq!(driver.app.notice, None, "{action:?}");
        assert!(!driver.app.documents.is_busy(), "{action:?}");
        assert_eq!(driver.content(), edited, "{action:?}");
    }
}

#[test]
fn a_folder_being_left_refuses_file_actions_and_says_why() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    driver.update(Message::CloseRequested);
    driver.type_text("// edited\n");

    for action in FILE_ACTIONS {
        driver.app.notice = None;
        driver.update(Message::Menu(action.clone()));
        assert_eq!(driver.app.notice.as_deref(), Some(DRAINING), "{action:?}");
        assert!(driver.app.prompt.is_none(), "{action:?}");
        assert!(!driver.app.documents.is_busy(), "{action:?}");
    }

    assert_eq!(driver.pump(), [SETTINGS], "the document isn't written");
    assert!(driver.exits());
}

#[test]
fn save_in_a_folder_without_an_open_file_does_nothing() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.open(&dir);
    driver.pump();
    driver.app.notice = None;

    driver.save();

    assert_eq!(driver.task.units(), 0);
    assert!(state(&driver).in_flight().is_none());
    assert!(!driver.app.documents.is_busy());
    assert_eq!(driver.app.notice, None);
}

#[test]
fn save_leaves_a_read_only_document_alone() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    driver.explore(explorer::Message::Open(path(".bulin/bulin/package.wesl")));
    for message in driver.outputs() {
        driver.update(message);
    }
    assert!(is_at(&driver, ".bulin/bulin/package.wesl"));

    driver.save();

    assert_eq!(driver.task.units(), 0);
    assert!(state(&driver).in_flight().is_none());
    assert_eq!(driver.app.notice, None);
}

#[test]
fn undo_and_redo_from_the_menu_update_the_preview() {
    let mut driver = Driver::new();
    let shader = driver.content();
    driver.type_text("@");
    assert!(driver.app.viewer.error().is_some());

    driver.update(Message::Menu(menu::Message::Undo));
    assert_eq!(driver.content(), shader);
    assert_eq!(driver.app.viewer.error(), None);
    assert!(!driver.app.is_dirty());

    driver.update(Message::Menu(menu::Message::Redo));
    assert_eq!(driver.content(), format!("@{shader}"));
    assert!(driver.app.viewer.error().is_some());
    assert!(driver.app.is_dirty());
}

#[test]
fn undo_from_the_menu_leaves_a_read_only_document_alone() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    let package = ".bulin/uniforms/package.wesl";
    driver.explore(explorer::Message::Open(path(package)));
    for message in driver.outputs() {
        driver.update(message);
    }
    assert!(is_at(&driver, package));
    let before = driver.content();
    // bulin rewrites the open file, which the editor takes in as a change that can be undone.
    add_time(&mut driver);
    driver.pump();
    let after = fs::read_to_string(dir.path().join(package)).unwrap();
    driver.changes(vec![changed(package, &after)]);
    assert_ne!(after, before);
    assert_eq!(driver.content(), after);

    driver.update(Message::Menu(menu::Message::Undo));

    assert_eq!(driver.content(), after);
    assert!(!driver.document().is_dirty());
}

#[test]
fn settings_and_find_from_the_menu_dont_return_focus_to_the_editor() {
    let mut driver = Driver::new();

    driver.update(Message::Menu(menu::Message::Settings));
    assert_eq!(driver.task.units(), 0);

    for action in [menu::Message::Find, menu::Message::Replace] {
        driver.update(Message::Menu(menu::Message::Show(menu::Title::Edit)));
        driver.update(Message::Menu(action.clone()));
        assert!(!driver.app.menu.is_active(), "{action:?}");
        assert_eq!(driver.task.units(), 1, "{action:?} focuses the find bar");
    }
}

/// What the app's subscriptions send when `key` is pressed with `modifiers`, where `status` tells
/// whether a widget takes it.
fn press(driver: &Driver, key: Key, modifiers: Modifiers, status: event::Status) -> Vec<Message> {
    let event = subscription::Event::Interaction {
        window: window::Id::unique(),
        event: iced::Event::Keyboard(keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: key::Physical::Code(key::Code::KeyS),
            location: keyboard::Location::Standard,
            modifiers,
            text: None,
            repeat: false,
        }),
        status,
    };
    let _runtime = driver.runtime.enter();
    let mut messages = Vec::new();
    for recipe in subscription::into_recipes(driver.app.subscription()) {
        let mut stream = recipe.stream(stream::iter([event.clone()]).boxed());
        while let Some(Some(message)) = stream.next().now_or_never() {
            messages.push(message);
        }
    }
    messages
}

#[test]
fn ctrl_s_saves_even_when_the_editor_takes_the_key() {
    let mut driver = Driver::new();
    let saves = |driver: &Driver, key: &str, modifiers: Modifiers| {
        let key = Key::Character(key.into());
        press(driver, key, modifiers, event::Status::Captured)
            .iter()
            .filter(|message| matches!(message, Message::Save))
            .count()
    };

    assert_eq!(saves(&driver, "s", Modifiers::COMMAND), 1);
    assert_eq!(saves(&driver, "s", Modifiers::empty()), 0);
    assert_eq!(saves(&driver, "d", Modifiers::COMMAND), 0);
    for held in [Modifiers::SHIFT, Modifiers::ALT] {
        assert_eq!(
            saves(&driver, "s", Modifiers::COMMAND | held),
            0,
            "{held:?}"
        );
    }

    driver.update(Message::Menu(menu::Message::Settings));
    assert_eq!(saves(&driver, "s", Modifiers::COMMAND), 1);
    driver.update(Message::Settings(settings::Message::Record(
        core::settings::Command::ToggleWhitespace,
    )));
    assert_eq!(
        saves(&driver, "s", Modifiers::COMMAND),
        0,
        "the chord is being recorded"
    );
}

#[test]
fn the_explorer_takes_the_arrow_keys_only_while_nothing_covers_it() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    let moves = |driver: &Driver, status: event::Status| {
        let key = Key::Named(key::Named::ArrowDown);
        press(driver, key, Modifiers::empty(), status)
            .iter()
            .filter(|message| {
                matches!(
                    message,
                    Message::Folder(folder::Message::Explorer(explorer::Message::Next))
                )
            })
            .count()
    };
    assert_eq!(moves(&driver, event::Status::Ignored), 0, "it has no focus");

    driver.explore(explorer::Message::Open(path("lib.wesl")));
    assert_eq!(moves(&driver, event::Status::Ignored), 1);
    assert_eq!(
        moves(&driver, event::Status::Captured),
        0,
        "the editor took it"
    );

    driver.explore(explorer::Message::Delete(path("lib.wesl")));
    assert!(driver.app.prompt.is_some());
    assert_eq!(moves(&driver, event::Status::Ignored), 0, "a question asks");
    driver.answer(Answer::Cancel);
    assert_eq!(moves(&driver, event::Status::Ignored), 1);

    driver.update(Message::Menu(menu::Message::Show(menu::Title::File)));
    assert_eq!(moves(&driver, event::Status::Ignored), 0, "a menu is open");
    driver.update(Message::Menu(menu::Message::Close));
    assert_eq!(moves(&driver, event::Status::Ignored), 1);
    driver.update(Message::Menu(menu::Message::Settings));
    assert_eq!(moves(&driver, event::Status::Ignored), 0, "a modal is open");
}

/// The messages the menus offer now, by name.
fn offered(driver: &Driver) -> Vec<String> {
    [menu::Title::File, menu::Title::Edit, menu::Title::View]
        .into_iter()
        .flat_map(|title| driver.app.entries(title))
        .filter_map(|entry| entry.message)
        .map(|message| format!("{message:?}"))
        .collect()
}

#[test]
fn closing_a_tab_shows_the_one_used_before_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut driver = Driver::new();
    let first = open_file(&mut driver, &dir, "first.wesl", LIB);
    open_file(&mut driver, &dir, "second.wesl", OTHER);
    let third = open_file(&mut driver, &dir, "third.wesl", MAIN);
    for id in [first, third] {
        driver.update(Message::Layout(layout::Message::Selected(
            layout::Tab::Document(id),
        )));
    }

    close(&mut driver, third);

    assert_eq!(driver.app.documents.active().unwrap().0, first);
    assert!(driver.app.layout.is_shown(layout::Tab::Document(first)));
}

#[test]
fn shortcuts_turn_and_close_the_tabs_unless_something_covers_them() {
    let dir = tempfile::tempdir().unwrap();
    let mut driver = Driver::new();
    let first = open_file(&mut driver, &dir, "first.wesl", LIB);
    let second = open_file(&mut driver, &dir, "second.wesl", OTHER);
    let press = |driver: &mut Driver, key: Key, modifiers| {
        driver.update(Message::KeyPressed {
            key,
            physical: key::Physical::Unidentified(key::NativeCode::Unidentified),
            modifiers,
        });
        driver.app.documents.active().map(|(id, _)| id)
    };
    let page_down = || Key::Named(key::Named::PageDown);
    let page_up = || Key::Named(key::Named::PageUp);

    assert_eq!(
        press(&mut driver, page_down(), Modifiers::CTRL),
        Some(first)
    );
    assert_eq!(press(&mut driver, page_up(), Modifiers::CTRL), Some(second));

    let right = Key::Named(key::Named::ArrowRight);
    press(&mut driver, right, Modifiers::CTRL | Modifiers::ALT);
    for tab in [first, second].map(layout::Tab::Document) {
        assert!(driver.app.layout.is_shown(tab), "side by side");
    }
    let digit = |digit: &str| Key::Character(digit.into());
    let ctrl = Modifiers::CTRL;
    assert_eq!(press(&mut driver, digit("1"), ctrl), Some(first));
    assert_eq!(press(&mut driver, digit("2"), ctrl), Some(second));

    driver.update(Message::Menu(menu::Message::Settings));
    let w = || Key::Character("w".into());
    press(&mut driver, w(), Modifiers::CTRL);
    assert_eq!(tabs(&driver).len(), 2);
    driver.update(Message::Escape);

    assert_eq!(press(&mut driver, w(), Modifiers::CTRL), Some(first));
    assert_eq!(tabs(&driver), ["first.wesl"]);
}

#[test]
fn the_menus_offer_every_action_of_a_project_and_of_a_folder() {
    let edit = ["Undo", "Redo", "Find", "Replace"];
    let find = ["ShowActions", "GoToFile"];
    let view = [
        "ShowPreview",
        "ShowUniforms",
        "NextTab",
        "PreviousTab",
        "MoveTabRight",
        "MoveTabLeft",
        "ToggleInlayHints",
        "ToggleWhitespace",
        "ToggleMinimap",
        "Settings",
    ];
    let mut driver = Driver::new();
    let project = [
        "NewFile",
        "OpenFile",
        "SaveFile",
        "SaveFileAs",
        "CloseTab",
        "NewProject",
        "OpenProject",
        "SaveProject",
        "SaveProjectAs",
        "OpenFolder",
    ];
    assert_eq!(
        offered(&driver),
        [&project[..], &edit, &find, &view].concat()
    );

    let dir = folder();
    driver.enter(&dir);
    let folder = [
        "SaveFile",
        "CloseTab",
        "OpenFolder",
        "OpenProject",
        "Show(Recent)",
        "CloseFolder",
    ];
    let explorer = ["ToggleExplorer"];
    assert_eq!(
        offered(&driver),
        [&folder[..], &edit, &find, &explorer, &view].concat()
    );

    driver.app.settings.editor.find = false;
    assert!(!offered(&driver).contains(&"Find".to_owned()));
}

#[test]
fn a_toggle_in_the_menu_changes_and_saves_the_setting() {
    let mut driver = Driver::new();
    let shown = driver.app.settings.editor.render_whitespace;

    driver.update(Message::Menu(menu::Message::ToggleWhitespace));

    assert_eq!(driver.app.settings.editor.render_whitespace, !shown);
    assert!(driver.app.settings_writer.is_saving());
}

#[test]
fn the_minimap_is_there_until_turned_off() {
    let mut driver = Driver::new();
    assert!(driver.app.settings.editor.minimap);

    driver.update(Message::Menu(menu::Message::ToggleMinimap));
    assert!(!driver.app.settings.editor.minimap);

    type_keys(&mut driver, "f1");
    find_and_pick(&mut driver, ">toggle minimap");
    assert!(driver.app.settings.editor.minimap);

    driver.update(Message::Menu(menu::Message::Settings));
    driver.update(Message::Settings(settings::Message::ToggleMinimap(false)));
    assert!(!driver.app.settings.editor.minimap);
    assert!(driver.app.settings_writer.is_saving());
}

#[test]
fn a_notice_can_be_dismissed() {
    let mut driver = Driver::new();
    driver.app.notice = Some("Could not save".to_owned());

    driver.update(Message::DismissNotice);

    assert_eq!(driver.app.notice, None);
}

#[test]
fn the_header_marks_unsaved_work() {
    let dir = tempfile::tempdir().unwrap();
    let mut driver = Driver::new();
    assert!(!driver.app.is_dirty());

    add_time(&mut driver);
    assert!(driver.app.is_dirty(), "a layout change dirties the project");

    let _ = dirty_project(&mut driver, &dir);
    assert!(driver.app.is_dirty());
}

#[test]
fn open_a_type_save_open_b_undo_leaves_b_unchanged() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);

    driver.type_text("// a\n");
    driver.save();
    driver.pump();
    driver.explore(explorer::Message::Open(path("other.wesl")));
    assert_eq!(driver.content(), OTHER);

    driver.update(Message::Menu(menu::Message::Undo));
    assert_eq!(driver.content(), OTHER);
    assert!(!driver.document().is_dirty());
}

#[test]
fn set_main_from_the_explorer_recompiles() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    assert_eq!(driver.app.viewer.error(), None);

    driver.explore(explorer::Message::SetMain(path("other.wesl")));
    let error = driver
        .app
        .viewer
        .error()
        .expect("other.wesl has no mainBulin");
    assert!(error.contains("mainBulin"), "{error}");
    driver.pump();
    let settings = fs::read_to_string(dir.path().join(SETTINGS)).unwrap();
    assert_eq!(
        Settings::from_json(&settings).unwrap().main,
        Some(path("other.wesl"))
    );

    driver.explore(explorer::Message::SetMain(path("main.wesl")));
    assert_eq!(driver.app.viewer.error(), None);
}

#[test]
fn folder_exits_queue_settings_before_the_drain() {
    let next = folder();
    let json = include_str!("../../assets/test_project.bulin");
    let exits = [
        Message::Menu(menu::Message::CloseFolder),
        Message::Opener(folder::opener::Message::FolderPicked(Some(
            next.path().to_owned(),
        ))),
        Message::Opener(folder::opener::Message::ProjectPicked(Ok((
            file::Name::from("/projects/test.bulin"),
            Arc::new(json.to_owned()),
        )))),
    ];
    let radius = |value| {
        let mut uniforms = Uniforms::default();
        uniforms.add("radius", Type::Float(value)).unwrap();
        uniforms
    };

    for exit in exits {
        let dir = folder();
        let settings = Settings::new(Some(path("main.wesl")), radius(0.5), None);
        fs::write(dir.path().join(SETTINGS), settings.to_json()).unwrap();
        let mut driver = Driver::new();
        driver.enter(&dir);
        add_time(&mut driver);
        driver.pump();
        driver.update(Message::Uniforms(uniforms::Message::set(
            "radius",
            Type::Float(0.7),
        )));
        let clock = driver.app.uniforms.clock();

        driver.update(exit.clone());
        assert!(driver.app.draining.is_some(), "{exit:?}");
        assert!(
            driver.is_folder(),
            "the folder stays open until its writes are done: {exit:?}"
        );
        assert_eq!(
            in_flight(&driver).map(|write| write.path),
            Some(path(SETTINGS)),
            "{exit:?}"
        );

        assert_eq!(driver.pump(), [SETTINGS], "{exit:?}");
        assert!(driver.app.draining.is_none(), "{exit:?}");
        assert!(
            !driver.is_folder() || driver.app.sessions == 2,
            "the exit goes on: {exit:?}"
        );
        let saved = fs::read_to_string(dir.path().join(SETTINGS)).unwrap();
        let saved = Settings::from_json(&saved).unwrap();
        assert_eq!(saved.uniforms, radius(0.7), "{exit:?}");
        assert_eq!(saved.clock, clock, "{exit:?}");
        assert!(clock.is_some());
    }
}

#[test]
fn project_mode_open_project_goes_through_the_opener() {
    let mut driver = Driver::new();
    let json = include_str!("../../assets/test_project_2.bulin");

    driver.update(Message::Opener(folder::opener::Message::ProjectPicked(Ok(
        (
            file::Name::from("/projects/test.bulin"),
            Arc::new(json.to_owned()),
        ),
    ))));

    assert!(matches!(&driver.app.mode, Mode::Project(state) if state.file().is_some()));
    assert_eq!(driver.content(), Project::from_json(json).unwrap().shader);
    assert_eq!(driver.app.viewer.error(), None);

    driver.update(Message::Opener(folder::opener::Message::ProjectPicked(Ok(
        (
            file::Name::from("/projects/broken.bulin"),
            Arc::new("not json".to_owned()),
        ),
    ))));
    assert!(
        driver
            .app
            .notice
            .as_deref()
            .is_some_and(|notice| notice.starts_with("Could not open the project"))
    );
}

#[test]
fn a_restart_drops_old_generations_without_panicking() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    let stale = driver.app.analyzer.generation();
    // Another client's event, which the running client would assert isn't its own.
    let (_other, mut other) = analyzer::Analyzer::start(analyzer::Workspace::Scratch);
    let event = driver.runtime.block_on(other.next()).unwrap();

    driver.update(Message::Menu(menu::Message::CloseFolder));
    driver.pump();
    assert!(!driver.is_folder());
    assert_ne!(driver.app.analyzer.generation(), stale);
    let mut events =
        iced_runtime::task::into_stream(std::mem::replace(&mut driver.task, Task::none()))
            .expect("leaving the folder streams the scratch analyzer's events");

    driver.update(Message::Analyzer(stale, event));
    driver.type_text("@");
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let status = driver.document().status(&driver.app.analyzer);
        if status.starts_with(|c: char| c.is_ascii_digit()) && !status.starts_with("0 errors") {
            break;
        }
        assert!(Instant::now() < deadline, "no error within 30 s: {status}");
        match events.next().now_or_never() {
            Some(Some(iced_runtime::Action::Output(message))) => driver.update(message),
            Some(Some(_)) => {}
            Some(None) => panic!("the analyzer's events ended"),
            None => thread::sleep(Duration::from_millis(10)),
        }
    }
}

/// Renames the folder entry `from` to `name`, in the same directory, through the explorer.
fn rename(driver: &mut Driver, from: &str, name: &str) {
    driver.explore(explorer::Message::Rename(path(from)));
    driver.explore(explorer::Message::Edited(name.to_owned()));
    driver.explore(explorer::Message::Submit);
}

/// Deletes the folder entry `file` through the explorer, answering the question with `answer`.
fn delete(driver: &mut Driver, file: &str, answer: Answer) {
    driver.explore(explorer::Message::Delete(path(file)));
    assert!(
        matches!(&driver.app.prompt, Some(Prompt::Delete { path: asked }) if *asked == path(file))
    );
    driver.answer(answer);
}

/// Lists the folder's root at `dir` for the explorer, as opening the folder does.
fn list_root(driver: &mut Driver, dir: &TempDir) {
    let handle = folder::Handle::new(dir.path().to_owned());
    let result = driver.runtime.block_on(folder::scan_dir(handle, None));
    driver.update(Message::Folder(folder::Message::Listed {
        session: driver.app.sessions,
        dir: None,
        result,
    }));
}

fn state(driver: &Driver) -> &folder::State {
    let Mode::Folder(state) = &driver.app.mode else {
        panic!("a folder is open");
    };
    state
}

fn is_at(driver: &Driver, file: &str) -> bool {
    matches!(driver.document().location(), document::Location::Folder(at) if *at == path(file))
}

#[test]
fn renaming_the_document_moves_it() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    driver.explore(explorer::Message::Open(path("other.wesl")));
    driver.type_text("x");

    rename(&mut driver, "other.wesl", "moved.wesl");
    assert!(matches!(
        state(&driver).in_flight(),
        Some(folder::Op::Rename { .. })
    ));
    // A save of the old path, queued behind the rename, finds the file gone.
    driver.save();
    driver.pump();

    assert!(is_at(&driver, "moved.wesl"));
    assert_eq!(driver.content(), format!("x{OTHER}"));
    assert!(driver.document().is_dirty());
    assert_eq!(driver.document().label(), "moved.wesl");
    assert!(!dir.path().join("other.wesl").exists());
    assert_eq!(
        fs::read_to_string(dir.path().join("moved.wesl")).unwrap(),
        OTHER
    );
    assert!(driver.app.prompt.is_none());
    assert!(driver.app.notice.is_some());
}

#[test]
fn a_rename_echo_before_its_completion_doesnt_touch_the_document() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    driver.explore(explorer::Message::Open(path("other.wesl")));

    rename(&mut driver, "other.wesl", "moved.wesl");
    driver.changes(vec![
        Change::Removed(path("other.wesl")),
        changed("moved.wesl", OTHER),
    ]);
    assert!(driver.app.prompt.is_none());
    assert_eq!(driver.app.notice, None);
    assert!(is_at(&driver, "other.wesl"));
    assert!(!driver.document().is_dirty());

    driver.pump();
    assert!(is_at(&driver, "moved.wesl"));
    assert!(driver.app.prompt.is_none());
    assert_eq!(driver.app.notice, None);
}

#[test]
fn renaming_the_main_file_updates_settings() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);

    rename(&mut driver, "main.wesl", "start.wesl");
    assert!(driver.pump().contains(&SETTINGS.to_owned()));

    let settings = fs::read_to_string(dir.path().join(SETTINGS)).unwrap();
    assert_eq!(
        Settings::from_json(&settings).unwrap().main,
        Some(path("start.wesl"))
    );
    assert!(is_at(&driver, "start.wesl"));
    assert!(state(&driver).files().contains_key(&path("start.wesl")));
    assert_eq!(driver.app.viewer.error(), None);
}

#[test]
fn renaming_a_directory_moves_the_document_inside_it() {
    let dir = folder();
    fs::create_dir(dir.path().join("shaders")).unwrap();
    fs::write(dir.path().join("shaders/noise.wesl"), OTHER).unwrap();
    let mut driver = Driver::new();
    driver.enter(&dir);
    driver.changes(vec![changed("shaders/noise.wesl", OTHER)]);
    driver.explore(explorer::Message::Open(path("shaders/noise.wesl")));
    assert_eq!(driver.content(), OTHER);

    rename(&mut driver, "shaders", "effects");
    driver.pump();

    assert!(is_at(&driver, "effects/noise.wesl"));
    assert_eq!(driver.content(), OTHER);
    assert!(dir.path().join("effects/noise.wesl").exists());
    assert!(!dir.path().join("shaders").exists());
    assert!(driver.app.prompt.is_none());
    assert_eq!(driver.app.notice, None);
}

#[test]
fn delete_asks_first() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    list_root(&mut driver, &dir);
    let other = Entry {
        kind: Kind::File,
        path: path("other.wesl"),
    };
    assert!(state(&driver).listing(None).unwrap().contains(&other));

    delete(&mut driver, "other.wesl", Answer::Cancel);
    assert!(driver.app.prompt.is_none());
    assert!(driver.pump().is_empty());
    assert!(dir.path().join("other.wesl").exists());

    delete(&mut driver, "other.wesl", Answer::Delete);
    assert_eq!(driver.pump(), ["other.wesl"]);
    assert!(!dir.path().join("other.wesl").exists());
    assert!(!state(&driver).files().contains_key(&path("other.wesl")));
    assert!(!state(&driver).listing(None).unwrap().contains(&other));
    assert_eq!(driver.app.notice, None);
}

#[test]
fn deleting_the_main_file_clears_it() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);

    delete(&mut driver, "main.wesl", Answer::Delete);
    driver.pump();

    let settings = fs::read_to_string(dir.path().join(SETTINGS)).unwrap();
    assert_eq!(Settings::from_json(&settings).unwrap().main, None);
    assert_eq!(
        driver.app.viewer.error(),
        Some("This folder has no main file. Set one in the explorer.")
    );
    assert!(driver.app.documents.active().is_none());
    assert!(driver.app.prompt.is_none());
}

#[test]
fn deleting_the_open_document_closes_it() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    driver.explore(explorer::Message::Open(path("other.wesl")));
    driver.type_text("x");

    delete(&mut driver, "other.wesl", Answer::Delete);
    driver.pump();

    assert_eq!(tabs(&driver), ["main.wesl"]);
    assert!(!driver.app.is_dirty());
    assert!(driver.app.prompt.is_none());
    assert_eq!(driver.app.viewer.error(), None, "the main file still runs");
}

#[test]
fn creating_an_existing_file_reports_it() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    list_root(&mut driver, &dir);

    driver.explore(explorer::Message::NewFile(None));
    driver.explore(explorer::Message::Edited("other.wesl".to_owned()));
    driver.explore(explorer::Message::Submit);
    driver.pump();
    let notice = driver.app.notice.take().unwrap();
    assert!(notice.contains("other.wesl already exists"), "{notice}");
    assert_eq!(
        fs::read_to_string(dir.path().join("other.wesl")).unwrap(),
        OTHER
    );

    driver.explore(explorer::Message::NewFile(None));
    driver.explore(explorer::Message::Submit);
    driver.explore(explorer::Message::NewFolder(None));
    driver.explore(explorer::Message::Edited("shaders".to_owned()));
    driver.explore(explorer::Message::Submit);
    assert_eq!(driver.pump(), ["untitled.wesl", "shaders"]);

    assert_eq!(
        fs::read_to_string(dir.path().join("untitled.wesl")).unwrap(),
        ""
    );
    assert!(dir.path().join("shaders").is_dir());
    let listing = state(&driver).listing(None).unwrap();
    for (kind, file) in [(Kind::File, "untitled.wesl"), (Kind::Dir, "shaders")] {
        let entry = Entry {
            kind,
            path: path(file),
        };
        assert!(listing.contains(&entry), "{listing:?}");
    }
    assert_eq!(driver.app.notice, None);
}

#[test]
fn the_window_bar_asks_about_unsaved_work_before_closing() {
    let mut driver = Driver::new();
    driver.type_text("// edited\n");

    driver.update(Message::Titlebar(titlebar::Message::Close));

    assert!(!driver.exits());
    assert!(driver.app.prompt.is_some());
}

/// The labels of the recent places, the latest first.
fn recent(driver: &Driver) -> Vec<String> {
    driver
        .app
        .recent
        .places()
        .iter()
        .map(recent::Place::label)
        .collect()
}

/// Opens the recent place `index` from the File menu, handing over what is read for it.
fn open_recent(driver: &mut Driver, index: usize) {
    let place = driver.app.recent.places()[index].clone();
    driver.update(Message::Menu(menu::Message::OpenRecent(place)));
    for message in driver.outputs() {
        if matches!(message, Message::Opener(_)) {
            driver.update(message);
        }
    }
}

#[test]
fn opened_folders_and_saved_projects_open_again_from_the_menu() {
    let dir = folder();
    let project = dir.path().join("sky.bulin");
    fs::write(&project, Project::untitled().to_json()).unwrap();
    let mut driver = Driver::new();
    assert!(!offered(&driver).contains(&"Show(Recent)".to_owned()));

    driver.enter(&dir);
    driver.update(Message::Opener(folder::opener::Message::ProjectPicked(Ok(
        (
            file::Name::from(project.to_str().unwrap()),
            Arc::new(Project::untitled().to_json()),
        ),
    ))));
    driver.pump();
    assert!(!driver.is_folder());
    let root = dir.path().display().to_string();
    let project = project.display().to_string();
    assert_eq!(recent(&driver), [project.clone(), root.clone()]);
    assert!(offered(&driver).contains(&"Show(Recent)".to_owned()));

    open_recent(&mut driver, 1);
    assert!(driver.app.opening_folder);
    driver.settings(dir.path());
    assert!(driver.is_folder());
    assert_eq!(recent(&driver), [root, project]);
}

#[test]
fn a_recent_place_asks_about_unsaved_changes_first() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    driver.update(Message::Menu(menu::Message::CloseFolder));
    driver.pump();
    assert!(!driver.is_folder());
    driver.type_text("// ");

    open_recent(&mut driver, 0);

    assert!(matches!(driver.app.prompt, Some(Prompt::Unsaved { .. })));
    assert!(!driver.is_folder());
}

#[test]
fn a_recent_place_that_is_gone_is_forgotten() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    driver.update(Message::Menu(menu::Message::CloseFolder));
    driver.pump();
    dir.close().unwrap();

    open_recent(&mut driver, 0);

    assert!(recent(&driver).is_empty());
    assert!(driver.app.notice.is_some());
    assert!(!driver.is_folder());
    assert!(driver.app.busy().is_none());
}

#[test]
fn picking_the_open_folder_or_clearing_the_list_leaves_the_folder_open() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    let session = driver.app.sessions;

    open_recent(&mut driver, 0);
    assert_eq!(driver.app.sessions, session);
    assert!(driver.app.busy().is_none());

    driver.update(Message::Menu(menu::Message::ClearRecent));
    assert!(recent(&driver).is_empty());
    assert!(driver.app.recent.last().is_some());
    assert!(driver.is_folder());
}

/// Hands over what the last update reads for the tabs that come back.
fn restore(driver: &mut Driver) {
    for message in driver.outputs() {
        if matches!(message, Message::TabsRead(..)) {
            driver.update(message);
        }
    }
}

/// The names of the open tabs' documents, sorted.
fn open_files(driver: &Driver) -> Vec<String> {
    let mut names = tabs(driver);
    names.sort();
    names
}

#[test]
fn a_folder_opens_with_the_tabs_it_had() {
    let dir = folder();
    fs::write(dir.path().join("notes.txt"), "not a shader").unwrap();
    let mut driver = Driver::new();
    driver.enter(&dir);
    for file in ["lib.wesl", "other.wesl"] {
        driver.explore(explorer::Message::Open(path(file)));
        driver.explore(explorer::Message::Open(path(file)));
    }
    driver.explore(explorer::Message::Open(path("notes.txt")));
    for message in driver.outputs() {
        driver.update(message);
    }
    // The main file closes, and the last tab gets a pane of its own.
    let (main, _) = driver.app.documents.at(&path("main.wesl")).unwrap();
    let close = layout::Message::Closed(layout::Tab::Document(main));
    driver.update(Message::Layout(close));
    let (lib, _) = driver.app.documents.at(&path("lib.wesl")).unwrap();
    let select = layout::Message::Selected(layout::Tab::Document(lib));
    driver.update(Message::Layout(select));
    driver.update(Message::Menu(menu::Message::MoveTabRight));
    let arrangement = |driver: &Driver| {
        let documents = &driver.app.documents;
        driver.app.layout.arrangement(|id| documents.tab(id))
    };
    let before = arrangement(&driver);
    assert_eq!(open_files(&driver), ["lib.wesl", "notes.txt", "other.wesl"]);

    driver.update(Message::Menu(menu::Message::CloseFolder));
    driver.pump();
    assert!(!driver.is_folder());
    driver.enter(&dir);
    assert_eq!(open_files(&driver), ["main.wesl"]);
    restore(&mut driver);

    assert_eq!(open_files(&driver), ["lib.wesl", "notes.txt", "other.wesl"]);
    assert_eq!(arrangement(&driver), before);
    assert_eq!(driver.document().name(), "lib.wesl");
    assert!(!driver.app.documents.leads(-1));

    // A file deleted meanwhile stays away, and nothing else does.
    driver.update(Message::Menu(menu::Message::CloseFolder));
    driver.pump();
    fs::remove_file(dir.path().join("other.wesl")).unwrap();
    driver.enter(&dir);
    restore(&mut driver);
    assert_eq!(open_files(&driver), ["lib.wesl", "notes.txt"]);
    assert_eq!(driver.app.notice, None);
}

#[test]
fn a_project_opens_with_the_files_that_were_open_beside_it() {
    let dir = folder();
    let project = dir.path().join("sky.bulin");
    fs::write(&project, Project::untitled().to_json()).unwrap();
    let open = |driver: &mut Driver| {
        driver.update(Message::Opener(folder::opener::Message::ProjectPicked(Ok(
            (
                file::Name::from(project.to_str().unwrap()),
                Arc::new(Project::untitled().to_json()),
            ),
        ))));
    };
    let mut driver = Driver::new();
    open(&mut driver);
    let main = driver.app.documents.active().unwrap().0;
    // A file opened over an untouched shader would take its place.
    driver.type_text("// ");
    let lib = dir.path().join("lib.wesl");
    driver.update(Message::Documents(documents::Message::FileOpened(Ok((
        file::Name::from(lib.to_str().unwrap()),
        Arc::new(LIB.to_owned()),
    )))));
    let close = layout::Message::Closed(layout::Tab::Document(main));
    driver.update(Message::Layout(close));
    assert_eq!(open_files(&driver), ["lib.wesl"]);

    driver.update(Message::Menu(menu::Message::NewProject));
    driver.answer(Answer::Discard);
    assert_eq!(open_files(&driver), ["New file"]);
    open(&mut driver);
    restore(&mut driver);

    assert_eq!(open_files(&driver), ["lib.wesl"]);
    assert_eq!(driver.content(), LIB);
    assert_eq!(driver.app.documents.shader(), Project::untitled().shader);
    assert!(!driver.app.is_dirty());
}

#[test]
fn tabs_that_arrive_after_the_folder_was_left_or_edited_lose_nothing() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    driver.explore(explorer::Message::Open(path("lib.wesl")));
    let (main, _) = driver.app.documents.at(&path("main.wesl")).unwrap();
    let close = layout::Message::Closed(layout::Tab::Document(main));
    driver.update(Message::Layout(close));
    driver.update(Message::Menu(menu::Message::CloseFolder));
    driver.pump();

    // The user types into the main file before it would close again.
    driver.enter(&dir);
    let read = driver.outputs();
    driver.type_text("// ");
    for message in read.clone() {
        driver.update(message);
    }
    assert_eq!(open_files(&driver), ["lib.wesl", "main.wesl"]);
    assert!(driver.app.is_dirty());

    driver.update(Message::Menu(menu::Message::CloseFolder));
    driver.answer(Answer::Discard);
    driver.pump();
    for message in read {
        driver.update(message);
    }
    assert_eq!(open_files(&driver), ["New file"]);
}

/// Presses the keys of `chords`, one after another, as no widget took them.
fn type_keys(driver: &mut Driver, chords: &str) {
    for chord in chords.split(' ') {
        let mut modifiers = Modifiers::empty();
        let (held, name) = chord.rsplit_once('+').unwrap_or(("", chord));
        for modifier in held.split('+') {
            modifiers |= match modifier {
                "ctrl" => Modifiers::CTRL,
                "shift" => Modifiers::SHIFT,
                "alt" => Modifiers::ALT,
                _ => Modifiers::empty(),
            };
        }
        let key = match name {
            "up" => Key::Named(key::Named::ArrowUp),
            "down" => Key::Named(key::Named::ArrowDown),
            "left" => Key::Named(key::Named::ArrowLeft),
            "right" => Key::Named(key::Named::ArrowRight),
            "end" => Key::Named(key::Named::End),
            "enter" => Key::Named(key::Named::Enter),
            "escape" => Key::Named(key::Named::Escape),
            "f9" => Key::Named(key::Named::F9),
            "f1" => Key::Named(key::Named::F1),
            "f3" => Key::Named(key::Named::F3),
            "f10" => Key::Named(key::Named::F10),
            letter => Key::Character(letter.into()),
        };
        let physical = key::Physical::Unidentified(key::NativeCode::Unidentified);
        // An open menu takes the keys in place of the shortcuts.
        let message = if driver.app.menu.is_active() {
            let chord = settings::keymap::chord(&key, physical, modifiers).unwrap();
            Message::Menu(menu::Message::Pressed(chord))
        } else {
            Message::KeyPressed {
                key,
                physical,
                modifiers,
            }
        };
        driver.update(message);
    }
}

/// Closes the dialog that asks for a folder without picking one.
fn cancel_opening(driver: &mut Driver) {
    let nothing = folder::opener::Message::FolderPicked(None);
    driver.update(Message::Opener(nothing));
    assert!(!driver.app.opener.is_busy());
}

/// Presses and releases Alt.
fn tap_alt(driver: &mut Driver) {
    // Everything that listens hears the key, in any order.
    let alt = Key::Named(key::Named::Alt);
    let mut messages = press(driver, alt, Modifiers::ALT, event::Status::Ignored);
    messages.sort_by_key(|message| !matches!(message, Message::Menu(_)));
    for message in messages {
        driver.update(message);
    }
    driver.update(Message::Menu(menu::Message::AltReleased));
}

#[test]
fn the_menus_are_walked_and_used_by_keys() {
    let settings = |driver: &Driver| matches!(driver.app.modal, Some(Modal::Settings(_)));
    for (keys, expected) in [
        ("alt+v s", true),
        ("alt+v up enter", true),
        ("alt+v end enter", true),
        ("alt+f left enter", false),
        ("alt+f left end enter", true),
        ("alt+e right s", true),
        ("alt+f alt+v s", true),
        ("f10 v s", true),
        ("f10 left down up enter", true),
        ("f10 left enter up enter", true),
        ("alt+f s", false),
        ("alt+v ctrl+s", false),
        ("alt+v escape s", false),
        ("f10 f10 v s", false),
    ] {
        let mut driver = Driver::new();
        type_keys(&mut driver, keys);
        assert_eq!(settings(&driver), expected, "{keys}");
        assert_eq!(
            driver.app.menu.is_active(),
            keys == "alt+v ctrl+s",
            "{keys}"
        );
    }
}

#[test]
fn alt_on_its_own_puts_the_keys_on_the_bar_and_takes_them_off() {
    let mut driver = Driver::new();
    tap_alt(&mut driver);
    assert!(driver.app.menu.is_active());
    tap_alt(&mut driver);
    assert!(!driver.app.menu.is_active());

    driver.update(Message::Menu(menu::Message::AltPressed));
    driver.update(Message::Menu(menu::Message::AltUsed));
    driver.update(Message::Menu(menu::Message::AltReleased));
    assert!(!driver.app.menu.is_active(), "Alt was held for a click");

    driver.update(Message::Menu(menu::Message::AltPressed));
    type_keys(&mut driver, "alt+pagedown alt+f");
    driver.update(Message::Menu(menu::Message::AltReleased));
    assert!(driver.app.menu.is_active(), "the menu it opened stays");
    type_keys(&mut driver, "escape");

    driver.update(Message::Menu(menu::Message::Settings));
    tap_alt(&mut driver);
    type_keys(&mut driver, "alt+f f10");
    assert!(!driver.app.menu.is_active(), "a modal is in front");
}

#[test]
fn the_recent_folders_open_by_keys() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    type_keys(&mut driver, "ctrl+k f");
    driver.pump();
    assert!(!driver.is_folder());

    let open = if cfg!(target_arch = "wasm32") {
        "alt+r"
    } else {
        "ctrl+r"
    };
    // Back to the File menu and in again, by arrow and by letter.
    for keys in ["enter", "left right enter", "left r enter"] {
        type_keys(&mut driver, open);
        type_keys(&mut driver, keys);
        assert!(!driver.app.menu.is_active(), "{keys}");
        assert!(driver.app.opener.is_busy(), "{keys}");
        cancel_opening(&mut driver);
    }
}

#[test]
fn two_chords_in_a_row_are_one_shortcut() {
    let mut driver = Driver::new();
    type_keys(&mut driver, "ctrl+k ctrl+o");
    assert!(driver.app.opener.is_busy());
    cancel_opening(&mut driver);

    type_keys(&mut driver, "ctrl+k x");
    assert_eq!(
        driver.app.notice.take().as_deref(),
        Some("Ctrl+K X is not a shortcut.")
    );
    type_keys(&mut driver, "ctrl+k escape");
    assert_eq!(driver.app.notice, None);
    assert!(driver.app.chord.is_none());

    type_keys(&mut driver, "ctrl+k");
    driver.update(Message::ChordDropped);
    type_keys(&mut driver, "ctrl+o");
    assert!(driver.app.documents.is_busy(), "a file opens");
    assert!(!driver.app.opener.is_busy());
}

#[test]
fn lines_are_commented_and_uncommented_by_keys() {
    let mut driver = Driver::new();
    let text = |driver: &Driver| driver.app.documents.active().unwrap().1.content();
    let before = text(&driver);

    type_keys(&mut driver, "ctrl+k ctrl+c ctrl+k ctrl+c");
    assert_eq!(text(&driver), format!("// // {before}"));

    type_keys(&mut driver, "ctrl+k ctrl+u ctrl+k ctrl+u ctrl+k ctrl+u");
    assert_eq!(text(&driver), before);
}

#[test]
fn comment_keys_leave_a_document_the_user_is_not_in_alone() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    let text = |driver: &Driver| driver.app.documents.active().unwrap().1.content();
    let before = text(&driver);

    type_keys(&mut driver, "ctrl+e ctrl+k ctrl+c");

    assert_eq!(text(&driver), before);
}

#[test]
fn a_menu_opened_by_keys_ignores_the_resting_mouse() {
    let mut driver = Driver::new();
    let entered = || Message::Menu(menu::Message::Entered(menu::Title::View, 4));
    type_keys(&mut driver, "alt+v end");
    driver.update(entered());
    type_keys(&mut driver, "enter");
    assert!(driver.app.modal.is_some());

    let mut driver = Driver::new();
    type_keys(&mut driver, "alt+v end");
    driver.update(Message::Menu(menu::Message::MouseMoved));
    driver.update(entered());
    type_keys(&mut driver, "enter");
    assert!(driver.app.modal.is_none(), "it picked what the mouse is on");
}

#[test]
fn a_letter_picks_one_entry_of_its_menu() {
    let dir = folder();
    let mut driver = Driver::new();
    for _ in 0..2 {
        for title in menu::Title::BAR.into_iter().chain([menu::Title::Recent]) {
            let entries = driver.app.entries(title);
            let mut letters: Vec<_> = entries.iter().filter_map(menu::Entry::letter).collect();
            let count = letters.len();
            if title != menu::Title::Recent {
                assert_eq!(count, entries.len(), "{title:?}");
            }
            letters.sort();
            letters.dedup();
            assert_eq!(letters.len(), count, "{title:?}");
        }
        driver.enter(&dir);
    }
}

#[test]
fn save_as_does_not_save_the_file_as_well() {
    let mut driver = Driver::new();
    type_keys(&mut driver, "ctrl+shift+s");
    assert!(driver.app.documents.is_busy());
}

#[test]
fn the_main_shader_can_be_shown_unless_it_is_in_front() {
    let can_show = |driver: &Driver| offered(driver).contains(&"ShowMain".to_owned());
    let dir = folder();
    let mut driver = Driver::new();
    assert!(!can_show(&driver));
    driver.update(Message::Menu(menu::Message::CloseTab));
    assert!(can_show(&driver), "the project's shader is closed");
    type_keys(&mut driver, "ctrl+alt+m");
    assert!(!can_show(&driver));

    driver.enter(&dir);
    assert!(!can_show(&driver));
    show(&mut driver, "lib.wesl", LIB, "shade");
    assert!(can_show(&driver), "another file is in front");
    type_keys(&mut driver, "ctrl+alt+m");
    assert_eq!(driver.content(), MAIN);
    assert!(!can_show(&driver));

    // The file opens again, to stay.
    driver.update(Message::Menu(menu::Message::CloseTab));
    assert_eq!(tabs(&driver), ["lib.wesl"]);
    type_keys(&mut driver, "ctrl+alt+m");
    let (id, document) = driver.app.documents.active().unwrap();
    assert_eq!(document.content(), MAIN);
    assert!(!driver.app.documents.is_temporary(id));

    // The preview may cover the file in the same pane.
    driver.update(Message::Menu(menu::Message::MoveTabRight));
    driver.update(Message::Menu(menu::Message::ShowPreview));
    assert!(!driver.app.layout.is_shown(layout::Tab::Document(id)));
    assert!(can_show(&driver), "the preview covers it");
    type_keys(&mut driver, "ctrl+alt+m");
    assert!(driver.app.layout.is_shown(layout::Tab::Document(id)));
}

#[test]
fn a_folder_without_a_main_file_has_none_to_show() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("lib.wesl"), LIB).unwrap();
    let mut driver = Driver::new();
    driver.enter(&dir);
    assert!(!offered(&driver).contains(&"ShowMain".to_owned()));
}

/// Whether the program the preview shows contains `color`.
fn previews(driver: &Driver, color: &str) -> bool {
    driver.app.viewer.wgsl().contains(color)
}

#[test]
fn the_preview_shows_the_tab_while_the_key_is_held() {
    let dir = folder();
    fs::write(dir.path().join("other.wesl"), COLORED).unwrap();
    fs::write(dir.path().join("notes.txt"), "not a shader").unwrap();
    let mut driver = Driver::new();
    driver.enter(&dir);
    driver.explore(explorer::Message::Open(path("other.wesl")));
    assert!(!previews(&driver, "0.123"), "the main file runs");

    type_keys(&mut driver, "f9");
    assert!(previews(&driver, "0.123"));
    // The file read for the preview must not decide what recompiles afterwards.
    driver.update(Message::PreviewTabEnded);
    assert!(!previews(&driver, "0.123"));
    driver.app.viewer.fail("stale".to_owned());
    driver.changes(vec![changed("lib.wesl", &LIB.replace("0.0", "0.5"))]);
    assert_eq!(driver.app.viewer.error(), None);

    // The preview follows the user, and says why a tab doesn't run.
    type_keys(&mut driver, "f9");
    driver.explore(explorer::Message::Open(path("lib.wesl")));
    let error = driver.app.viewer.error().unwrap();
    assert!(error.contains("mainBulin"), "{error}");
    driver.explore(explorer::Message::Open(path("notes.txt")));
    for message in driver.outputs() {
        driver.update(message);
    }
    assert_eq!(
        driver.app.viewer.error(),
        Some("notes.txt is not a shader.")
    );
    driver.update(Message::PreviewTabEnded);
    assert_eq!(driver.app.viewer.error(), None);

    driver.update(Message::Menu(menu::Message::Settings));
    type_keys(&mut driver, "f9");
    assert!(!driver.app.is_previewing_tab, "a modal is in front");
}

#[test]
fn a_project_previews_another_shader_without_changing_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let mut driver = Driver::new();
    pick_project(&mut driver, &dir);
    let shader = driver.app.documents.shader();
    open_file(&mut driver, &dir, "second.wesl", COLORED);

    type_keys(&mut driver, "f9");
    assert!(previews(&driver, "0.123"));
    assert_eq!(driver.app.documents.shader(), shader);
    assert!(!driver.app.is_dirty());
    driver.type_text("@");
    assert!(driver.app.viewer.error().is_some(), "typing shows at once");
    driver.update(Message::PreviewTabEnded);
    assert_eq!(driver.app.viewer.error(), None);
    assert!(!previews(&driver, "0.123"));
}

#[test]
fn releasing_the_key_or_leaving_the_window_ends_the_tab_preview() {
    let driver = Driver::new();
    let ends = |event: iced::Event| {
        let event = subscription::Event::Interaction {
            window: window::Id::unique(),
            event,
            status: event::Status::Captured,
        };
        let _runtime = driver.runtime.enter();
        subscription::into_recipes(driver.app.subscription())
            .into_iter()
            .any(|recipe| {
                let mut stream = recipe.stream(stream::iter([event.clone()]).boxed());
                matches!(
                    stream.next().now_or_never(),
                    Some(Some(Message::PreviewTabEnded))
                )
            })
    };
    let released = |named| {
        iced::Event::Keyboard(keyboard::Event::KeyReleased {
            key: Key::Named(named),
            modified_key: Key::Named(named),
            physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
            location: keyboard::Location::Standard,
            modifiers: Modifiers::SHIFT,
        })
    };
    assert!(ends(released(key::Named::F9)));
    assert!(!ends(released(key::Named::F8)));
    assert!(ends(iced::Event::Window(window::Event::Unfocused)));
}

#[test]
fn the_tab_becomes_the_main_shader_by_keys() {
    let can_set = |driver: &Driver| offered(driver).contains(&"SetMain".to_owned());
    let set = "ctrl+shift+alt+m";
    let dir = folder();
    let mut driver = Driver::new();
    let first = driver.app.documents.active().unwrap().0;
    assert!(!can_set(&driver), "it is the main shader");
    driver.type_text("x");
    let id = open_file(&mut driver, &dir, "other.wesl", COLORED);
    assert!(can_set(&driver));
    type_keys(&mut driver, set);
    assert!(driver.app.documents.is_main(id));
    assert!(!driver.app.documents.is_main(first));
    assert!(previews(&driver, "0.123"));
    assert!(!can_set(&driver));

    let dir = folder();
    fs::write(dir.path().join("other.wesl"), COLORED).unwrap();
    let mut driver = Driver::new();
    driver.enter(&dir);
    assert!(!can_set(&driver));
    driver.explore(explorer::Message::Open(path("other.wesl")));
    type_keys(&mut driver, set);
    driver.pump();
    assert!(previews(&driver, "0.123"));
    let settings = fs::read_to_string(dir.path().join(SETTINGS)).unwrap();
    assert_eq!(
        Settings::from_json(&settings).unwrap().main,
        Some(path("other.wesl"))
    );

    driver.explore(explorer::Message::Open(path("wesl.toml")));
    assert!(!can_set(&driver), "not a shader");
}

#[test]
fn the_explorer_takes_the_keys_by_shortcut() {
    // What the arrow keys and Enter reach, as no widget takes them.
    let walk = |driver: &mut Driver, named: key::Named| {
        let messages = press(
            driver,
            Key::Named(named),
            Modifiers::empty(),
            event::Status::Ignored,
        );
        for message in messages {
            driver.update(message);
        }
    };
    let dir = folder();
    let mut driver = Driver::new();
    type_keys(&mut driver, "ctrl+e");
    driver.enter(&dir);
    list_root(&mut driver, &dir);

    for (keys, opened) in [("ctrl+e", "other.wesl"), ("ctrl+0", "wesl.toml")] {
        type_keys(&mut driver, keys);
        // It starts on the open file, whose next one opens.
        walk(&mut driver, key::Named::ArrowDown);
        walk(&mut driver, key::Named::Enter);
        assert!(is_at(&driver, opened), "{keys}");
    }

    // A menu gives the keys back.
    type_keys(&mut driver, "ctrl+e f10 escape");
    assert!(state(&driver).is_explorer_focused());

    // Turning to a pane takes the keys back, unless there is no such pane.
    type_keys(&mut driver, "ctrl+0 ctrl+9");
    walk(&mut driver, key::Named::ArrowUp);
    walk(&mut driver, key::Named::Enter);
    assert!(is_at(&driver, "other.wesl"));
    walk(&mut driver, key::Named::ArrowUp);
    type_keys(&mut driver, "ctrl+1");
    walk(&mut driver, key::Named::Enter);
    assert!(is_at(&driver, "other.wesl"));
}

#[test]
fn the_explorer_collapses_and_comes_back() {
    let dir = folder();
    let mut driver = Driver::new();
    let is_collapsed = |driver: &Driver| driver.app.layout.is_sidebar_collapsed();
    type_keys(&mut driver, "ctrl+b");
    assert!(!is_collapsed(&driver), "a project has no explorer");

    driver.enter(&dir);
    type_keys(&mut driver, "ctrl+b");
    assert!(is_collapsed(&driver));
    type_keys(&mut driver, "ctrl+b");
    assert!(!is_collapsed(&driver));

    // Collapsing takes the keys from it, by whatever way.
    let is_in_explorer = |driver: &Driver| match &driver.app.mode {
        Mode::Folder(state) => state.is_in_explorer(),
        Mode::Project(_) => false,
    };
    for collapse in [
        Message::Menu(menu::Message::ToggleExplorer),
        Message::Layout(layout::Message::SidebarResized(None)),
    ] {
        type_keys(&mut driver, "ctrl+e");
        assert!(!is_collapsed(&driver), "focusing it brings it back");
        driver.explore(explorer::Message::NewFile(None));
        assert!(is_in_explorer(&driver));
        driver.update(collapse);
        assert!(is_collapsed(&driver));
        assert!(!is_in_explorer(&driver));
    }
}

#[test]
fn a_folder_remembers_that_its_explorer_is_collapsed() {
    let (dir, other) = (folder(), folder());
    let mut driver = Driver::new();
    driver.enter(&dir);
    type_keys(&mut driver, "ctrl+b");

    let close = |driver: &mut Driver| {
        driver.update(Message::Menu(menu::Message::CloseFolder));
        driver.pump();
    };
    close(&mut driver);
    driver.enter(&other);
    assert!(driver.is_folder());
    assert!(!driver.app.layout.is_sidebar_collapsed(), "it is new");

    close(&mut driver);
    driver.enter(&dir);
    assert!(driver.app.layout.is_sidebar_collapsed());
    restore(&mut driver);
    assert!(driver.app.layout.is_sidebar_collapsed());
}

/// Types `text` into the open palette and picks the best match.
fn find_and_pick(driver: &mut Driver, text: &str) {
    assert!(matches!(driver.app.modal, Some(Modal::Palette(_))));
    driver.update(Message::Palette(palette::Message::Typed(text.to_owned())));
    driver.update(Message::Palette(palette::Message::Submitted));
}

/// Adds `time` through the palette.
fn add_time(driver: &mut Driver) {
    type_keys(driver, "f1");
    find_and_pick(driver, ">add time");
}

/// The names of the actions the palette offers now.
fn actions(driver: &Driver) -> Vec<String> {
    let actions = driver.app.actions();
    actions.into_iter().map(|entry| entry.label).collect()
}

/// The paths of the files the palette offers for those storage lists.
fn files(driver: &Driver, listed: &[&str]) -> Vec<String> {
    let files = driver
        .app
        .files(listed.iter().map(|file| path(file)).collect());
    files
        .into_iter()
        .map(|entry| match entry.detail.as_str() {
            "" => entry.label,
            detail => format!("{detail}/{}", entry.label),
        })
        .collect()
}

#[test]
fn the_palette_offers_every_command() {
    let dir = folder();
    let mut driver = Driver::new();
    let mut offered = actions(&driver);
    driver.enter(&dir);
    type_keys(&mut driver, "ctrl+alt+right");
    driver.explore(explorer::Message::Open(path("lib.wesl")));
    offered.extend(actions(&driver));

    for command in core::settings::Command::ALL {
        let is_left_out = matches!(
            command,
            // The first is what shows them, and the second lasts while its key is held.
            core::settings::Command::ShowActions
                | core::settings::Command::PreviewTab
                // The user hasn't gone back.
                | core::settings::Command::GoForward
        ) || command.pane().is_some_and(|number| number > 3);
        let label = command.label().to_owned();
        assert_eq!(offered.contains(&label), !is_left_out, "{label}");
    }
    for label in ["Save", "Save File", "Find", "Replace", "New Folder"] {
        assert!(offered.contains(&label.to_owned()), "{label}");
    }
}

#[test]
fn an_action_offered_twice_is_named_once() {
    let dir = folder();
    let mut driver = Driver::new();
    for _ in 0..2 {
        let mut offered = actions(&driver);
        let count = offered.len();
        offered.dedup();
        assert_eq!(offered.len(), count);
        driver.enter(&dir);
    }
}

#[test]
fn actions_run_from_the_palette() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    let before = driver.content();

    for keys in ["ctrl+shift+p", "f1"] {
        type_keys(&mut driver, keys);
        find_and_pick(&mut driver, ">toggle line comment");
        assert!(driver.app.modal.is_none());
    }
    assert_eq!(driver.content(), before);
    type_keys(&mut driver, "f1");
    find_and_pick(&mut driver, ">add line comment");
    assert_eq!(driver.content(), format!("// {before}"));
    type_keys(&mut driver, "f1");
    find_and_pick(&mut driver, ">undo");
    assert_eq!(driver.content(), before);

    type_keys(&mut driver, "f1");
    find_and_pick(&mut driver, ">toggle explorer");
    assert!(driver.app.layout.is_sidebar_collapsed());
    type_keys(&mut driver, "f1");
    find_and_pick(&mut driver, ">new folder");
    assert!(!driver.app.layout.is_sidebar_collapsed());
    assert!(state(&driver).is_in_explorer());

    type_keys(&mut driver, "f1");
    find_and_pick(&mut driver, ">open settings");
    assert!(matches!(driver.app.modal, Some(Modal::Settings(_))));
    type_keys(&mut driver, "ctrl+p");
    assert!(matches!(driver.app.modal, Some(Modal::Settings(_))));
}

#[test]
fn time_stops_and_restarts_from_the_palette() {
    let mut driver = Driver::new();
    assert!(!actions(&driver).contains(&"Pause Time".to_owned()));
    add_time(&mut driver);

    type_keys(&mut driver, "f1");
    find_and_pick(&mut driver, ">pause time");

    assert!(!driver.app.uniforms.clock().unwrap().is_running());
    assert!(actions(&driver).contains(&"Start Time".to_owned()));
}

#[test]
fn a_uniform_is_added_from_the_palette_and_from_the_tab() {
    use uniforms::candidate;

    let mut driver = Driver::new();
    let names = |driver: &Driver| -> Vec<String> {
        let uniforms = driver.app.uniforms.uniforms();
        uniforms.iter().map(|it| it.name().to_owned()).collect()
    };
    let submit = |driver: &mut Driver, name: &str| {
        assert!(matches!(driver.app.modal, Some(Modal::Candidate(_))));
        for message in [
            candidate::Message::NameChanged(name.to_owned()),
            candidate::Message::Submit,
        ] {
            driver.update(Message::Candidate(message));
        }
    };

    type_keys(&mut driver, "f1");
    find_and_pick(&mut driver, ">add uniform");
    let color = Type::Col3((0.5, 0.5, 0.5));
    driver.update(Message::Candidate(candidate::Message::Selected(color)));
    submit(&mut driver, "tint");
    assert!(driver.app.modal.is_none());
    assert!(driver.app.is_dirty());
    let uniforms = driver.app.uniforms.uniforms();
    assert_eq!(uniforms.iter().next().unwrap().value, color);

    // A name that is taken stays for the user to correct.
    driver.update(Message::Uniforms(uniforms::Message::New));
    submit(&mut driver, "tint");
    assert_eq!(names(&driver), ["tint"]);
    submit(&mut driver, "radius");
    assert!(driver.app.modal.is_none());
    assert_eq!(names(&driver), ["tint", "radius"]);

    assert_eq!(driver.app.uniforms.time(), None);
    driver.update(Message::Uniforms(uniforms::Message::New));
    driver.update(Message::Candidate(candidate::Message::AddTime));
    assert!(driver.app.modal.is_none());
    assert!(driver.app.uniforms.time().is_some());
    assert!(!actions(&driver).contains(&"Add Time".to_owned()));

    driver.update(Message::Uniforms(uniforms::Message::New));
    driver.update(Message::Escape);
    assert!(driver.app.modal.is_none());
}

#[test]
fn the_find_bar_leaves_the_keys_to_a_panel_over_it() {
    let mut driver = Driver::new();
    let reaches_the_editor = |driver: &Driver, named: key::Named| {
        press(
            driver,
            Key::Named(named),
            Modifiers::empty(),
            event::Status::Ignored,
        )
        .iter()
        .any(|message| matches!(message, Message::Documents(_)))
    };
    for named in [key::Named::Tab, key::Named::Escape] {
        assert!(reaches_the_editor(&driver, named));
    }

    driver.update(Message::Uniforms(uniforms::Message::New));

    for named in [key::Named::Tab, key::Named::Escape] {
        assert!(!reaches_the_editor(&driver, named));
    }
}

#[test]
fn the_actions_used_last_come_first() {
    let mut driver = Driver::new();
    let by_name = actions(&driver);
    assert!(by_name.is_sorted());

    for action in [">toggle whitespace", ">toggle inlay hints"] {
        type_keys(&mut driver, "f1");
        find_and_pick(&mut driver, action);
    }

    let used = ["Toggle Inlay Hints", "Toggle Whitespace"];
    let offered = actions(&driver);
    assert_eq!(offered[..2], used);
    assert!(offered[2..].is_sorted());
    assert_eq!(offered.len(), by_name.len());
}

#[test]
fn f3_goes_through_what_the_find_bar_found() {
    use matcha_iced::Event;

    let mut driver = Driver::new();
    driver.type_text("zq1 zq2 zq3 ");
    for event in [
        Event::OpenFind,
        Event::ToggleRegex,
        Event::FindQuery("zq.".to_owned()),
    ] {
        driver.edit(document::Message::Editor(event));
    }
    let press = |driver: &mut Driver, keys: &str| {
        type_keys(driver, keys);
        driver.document().selected()
    };

    // The caret is behind the last match.
    assert_eq!(press(&mut driver, "f3"), "zq1");
    assert_eq!(press(&mut driver, "f3"), "zq2");
    assert_eq!(press(&mut driver, "shift+f3"), "zq1");

    // A closed find bar opens again with the same text.
    driver.edit(document::Message::Editor(Event::CloseFind));
    assert_eq!(press(&mut driver, "f3"), "zq2");
    driver.edit(document::Message::Editor(Event::CloseFind));
    type_keys(&mut driver, "f1");
    find_and_pick(&mut driver, ">find next");
    assert_eq!(driver.document().selected(), "zq3");
}

#[test]
fn escape_closes_the_palette() {
    let mut driver = Driver::new();
    type_keys(&mut driver, "ctrl+p");
    // The other shortcuts wait meanwhile.
    type_keys(&mut driver, "ctrl+w");
    assert_eq!(tabs(&driver).len(), 1);

    driver.update(Message::Escape);

    assert!(driver.app.modal.is_none());
}

#[test]
fn files_open_from_the_palette_to_stay() {
    let dir = folder();
    fs::write(dir.path().join("notes.txt"), "not a shader").unwrap();
    let mut driver = Driver::new();
    driver.enter(&dir);

    for file in ["lib.wesl", "other.wesl"] {
        type_keys(&mut driver, "ctrl+p");
        find_and_pick(&mut driver, file);
        assert_eq!(driver.document().name(), file);
    }
    assert_eq!(open_files(&driver), ["lib.wesl", "main.wesl", "other.wesl"]);

    // Storage lists the files that aren't shaders.
    type_keys(&mut driver, "ctrl+p");
    let listed = driver
        .outputs()
        .into_iter()
        .find(|message| matches!(message, Message::FilesListed(..)));
    driver.update(listed.expect("opening it lists the files"));
    find_and_pick(&mut driver, "notes");
    for message in driver.outputs() {
        driver.update(message);
    }
    assert_eq!(driver.document().name(), "notes.txt");
}

#[test]
fn the_files_used_last_come_first() {
    let dir = folder();
    let mut driver = Driver::new();
    driver.enter(&dir);
    for file in ["other.wesl", "lib.wesl"] {
        type_keys(&mut driver, "ctrl+p");
        find_and_pick(&mut driver, file);
    }
    let listed = [
        ".bulin/settings.json",
        "wesl.toml",
        "sub/a.wesl",
        "lib.wesl",
        "main.wesl",
        "other.wesl",
    ];
    assert_eq!(
        files(&driver, &listed),
        [
            "other.wesl",
            "main.wesl",
            "lib.wesl",
            "sub/a.wesl",
            "wesl.toml",
            ".bulin/settings.json"
        ]
    );

    // Picking right away goes back and forth between two files.
    type_keys(&mut driver, "ctrl+p");
    driver.update(Message::Palette(palette::Message::Submitted));
    assert_eq!(driver.document().name(), "other.wesl");
}

#[test]
fn the_palette_closes_with_the_folder_it_is_about() {
    let dir = folder();
    let mut driver = Driver::new();
    type_keys(&mut driver, "ctrl+p");
    driver.enter(&dir);
    assert!(driver.app.modal.is_none());

    type_keys(&mut driver, "ctrl+p");
    driver.update(Message::FilesListed(0, Ok(vec![path("stale.wesl")])));
    driver.update(Message::Palette(palette::Message::Typed(
        "stale".to_owned(),
    )));
    driver.update(Message::Palette(palette::Message::Submitted));
    assert!(driver.app.modal.is_some(), "it isn't in this folder");
}
