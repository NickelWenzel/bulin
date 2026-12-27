use iced::keyboard::key;
use iced::{Event, Subscription, event, window};

use super::*;

impl Application {
    pub fn subscription(&self) -> Subscription<Message> {
        // The chord being recorded must reach no shortcut, no editor and not the Escape that
        // closes the modal. The clock takes no keys, so the preview keeps running.
        if let Some(Modal::Settings(state)) = &self.modal
            && state.is_recording()
        {
            return Subscription::batch([
                state.subscription().map(Message::Settings),
                self.uniforms.subscription().map(Message::Uniforms),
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
            Mode::Project { .. } => Subscription::none(),
        };

        Subscription::batch([
            self.document.subscription().map(Message::Document),
            save,
            self.uniforms.subscription().map(Message::Uniforms),
            folder,
            escape,
            shortcuts,
            window::close_requests().map(|_| Message::CloseRequested),
        ])
    }
}
