use iced::keyboard::key;
use iced::{Event, Subscription, event, mouse, window};

use super::*;

impl Application {
    pub fn subscription(&self) -> Subscription<Message> {
        let unload_warning = if self.is_dirty() {
            file::warn_on_unload()
        } else {
            Subscription::none()
        };

        let system_theme = theme::system::changes().map(|is_dark| Message::SystemTheme { is_dark });

        // The listener takes no captures, so the chords come with each event. Releasing a modifier
        // first still leaves the key held.
        let chords = self
            .settings
            .keybindings
            .chords(core::settings::Command::PreviewTab);
        let preview_ended = event::listen_with(|event, _status, _window| match event {
            Event::Keyboard(keyboard::Event::KeyReleased { .. })
            | Event::Window(window::Event::Unfocused) => Some(event),
            _ => None,
        })
        .with(chords)
        .filter_map(|(chords, event)| match event {
            Event::Keyboard(keyboard::Event::KeyReleased {
                key,
                physical_key,
                modifiers,
                ..
            }) => {
                let released = settings::keymap::chord(&key, physical_key, modifiers)?;
                chords
                    .iter()
                    .any(|chord| chord.key == released.key)
                    .then_some(Message::PreviewTabEnded)
            }
            // Its release goes to another window.
            _ => Some(Message::PreviewTabEnded),
        });

        // The chord being recorded must reach no shortcut, no editor and not the Escape that
        // closes the modal. The clock and the unload warning take no keys, so they keep running.
        if let Some(Modal::Settings(state)) = &self.modal
            && state.is_recording()
        {
            return Subscription::batch([
                self.titlebar.subscription().map(Message::Titlebar),
                state.subscription().map(Message::Settings),
                self.uniforms.subscription().map(Message::Uniforms),
                unload_warning,
                system_theme,
                preview_ended,
            ]);
        }

        // Escape answers a question or closes the library or a modal even while the editor holds
        // focus and captures keys.
        let escape = event::listen_with(|event, _status, _window| match event {
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(key::Named::Escape),
                ..
            }) => Some(Message::Escape),
            _ => None,
        });

        // The editor captures keys while it holds focus, so whether one was captured is ignored.
        // With Shift or Alt it is another shortcut.
        let save = event::listen_with(|event, _status, _window| match event {
            Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. })
                if modifiers.command()
                    && !modifiers.shift()
                    && !modifiers.alt()
                    && key.as_ref() == keyboard::Key::Character("s") =>
            {
                Some(Message::Save)
            }
            _ => None,
        });

        let shortcuts = keyboard::listen().filter_map(|event| match event {
            keyboard::Event::KeyPressed {
                key,
                physical_key,
                modifiers,
                repeat: false,
                ..
            } => Some(Message::KeyPressed {
                key,
                physical: physical_key,
                modifiers,
            }),
            _ => None,
        });
        // An open menu takes the keys itself.
        let shortcuts = if self.menu.is_active() {
            Subscription::none()
        } else {
            shortcuts
        };
        let chord = if self.chord.is_some() {
            event::listen_with(|event, _status, _window| {
                matches!(
                    event,
                    Event::Mouse(mouse::Event::ButtonPressed(_))
                        | Event::Window(window::Event::Unfocused)
                )
                .then_some(Message::ChordDropped)
            })
        } else {
            Subscription::none()
        };
        let folder = match &self.mode {
            Mode::Folder(state) => state.subscription().map(Message::Folder),
            Mode::Project(_) => Subscription::none(),
        };
        // Behind a menu, a modal, a question or a dialog, an arrow key or Enter would act on entries the
        // user isn't looking at.
        let explorer = match &self.mode {
            Mode::Folder(state) if !self.is_covered() => state.keys().map(Message::Folder),
            Mode::Folder(_) | Mode::Project(_) => Subscription::none(),
        };

        let panel = match &self.modal {
            Some(Modal::Palette(state)) => state.subscription().map(Message::Palette),
            Some(Modal::Settings(_)) | None => Subscription::none(),
            Some(Modal::Candidate(state)) => state.subscription().map(Message::Candidate),
        };

        Subscription::batch([
            self.documents
                .subscription(
                    |id| self.layout.is_shown(layout::Tab::Document(id)),
                    // Behind a modal, a question or a dialog, the find bar would take Tab and
                    // Escape from what the user looks at, and Ctrl+F would open it.
                    self.menu.is_active() || !self.is_covered(),
                )
                .map(Message::Documents),
            save,
            self.uniforms.subscription().map(Message::Uniforms),
            folder,
            explorer,
            panel,
            self.recent.subscription().map(Message::Recent),
            unload_warning,
            system_theme,
            escape,
            shortcuts,
            preview_ended,
            chord,
            self.menu.subscription().map(Message::Menu),
            self.titlebar.subscription().map(Message::Titlebar),
            window::close_requests().map(|_| Message::CloseRequested),
        ])
    }
}
