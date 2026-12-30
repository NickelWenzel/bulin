pub use bulin_core as core;

mod action;
mod analyzer;
mod application;
mod control;
mod document;
mod documents;
mod explorer;
mod file;
mod folder;
mod history;
mod layout;
mod menu;
mod palette;
mod project;
mod prompt;
mod recent;
mod settings;
mod theme;
mod titlebar;
mod uniforms;
mod viewer;

use application::Application;

fn main() -> iced::Result {
    #[cfg(target_arch = "wasm32")]
    {
        console_log::init().expect("Initialize logger");
        std::panic::set_hook(Box::new(console_error_panic_hook::hook));
    }

    #[cfg(not(target_arch = "wasm32"))]
    tracing_subscriber::fmt::init();

    iced::application::timed(
        Application::new,
        Application::update,
        Application::subscription,
        Application::view,
    )
    // A close request first asks about unsaved work and waits for the folder's writes.
    .exit_on_close_request(false)
    // The app draws its own window bar, which holds the menus.
    .decorations(!Application::DRAWS_WINDOW_BAR)
    .title(Application::title)
    .theme(Application::theme)
    .settings(Application::settings())
    .fonts(matcha_iced::required_fonts().iter().copied())
    .run()
}
