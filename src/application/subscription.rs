use iced::keyboard::key;
use iced::{Event, Subscription, event, window};

use super::transition::Busy;
use super::*;

impl Application {
    pub fn subscription(&self) -> Subscription<Message> {
        let unload_warning = if self.is_dirty() {
            file::warn_on_unload()
        } else {
            Subscription::none()
        };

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
        let save = event::listen_with(|event, _status, _window| match event {
            Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. })
                if modifiers.command() && key.as_ref() == keyboard::Key::Character("s") =>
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
        let folder = match &self.mode {
            Mode::Folder(state) => state.subscription().map(Message::Folder),
            Mode::Project(_) => Subscription::none(),
        };
        // Behind a menu, a modal, a question or a dialog, an arrow key or Enter would act on entries the
        // user isn't looking at.
        let covered = self.menu.is_some()
            || self.modal.is_some()
            || matches!(self.busy(), Some(Busy::Prompt | Busy::Dialog));
        let explorer = match &self.mode {
            Mode::Folder(state) if !covered => state.keys().map(Message::Folder),
            Mode::Folder(_) | Mode::Project(_) => Subscription::none(),
        };

        Subscription::batch([
            self.documents
                .subscription(|id| self.layout.is_shown(layout::Tab::Document(id)))
                .map(Message::Documents),
            save,
            self.uniforms.subscription().map(Message::Uniforms),
            folder,
            explorer,
            unload_warning,
            escape,
            shortcuts,
            self.titlebar.subscription().map(Message::Titlebar),
            window::close_requests().map(|_| Message::CloseRequested),
        ])
    }
}
