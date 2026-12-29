//! Whether the system is dark, or the browser on the web.

use std::time::Duration;

use iced::Subscription;
use iced::futures::StreamExt;
use mundy::{ColorScheme, Interest, Preferences};

/// How long the start waits for an answer. A later one arrives through [`changes`].
const PATIENCE: Duration = Duration::from_millis(200);

/// Whether the system is dark now. It blocks and only works on the main thread, so it is for the
/// start, where it spares the user a flash of the other theme.
pub fn is_dark() -> bool {
    Preferences::once_blocking(Interest::ColorScheme, PATIENCE).is_some_and(prefers_dark)
}

/// Whether the system is dark, now and whenever that changes.
pub fn changes() -> Subscription<bool> {
    Subscription::run(|| Preferences::stream(Interest::ColorScheme).map(prefers_dark))
}

/// Without a preference it is light, as in browsers. GNOME has none in its light style.
fn prefers_dark(preferences: Preferences) -> bool {
    match preferences.color_scheme {
        ColorScheme::Dark => true,
        ColorScheme::Light | ColorScheme::NoPreference => false,
    }
}
