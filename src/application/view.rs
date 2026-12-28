use iced::widget::{button, center, column, container, mouse_area, opaque, row, stack, text};
use iced::{Center, Element, Fill, Font, Length, Theme, color};

use super::*;

impl Application {
    pub fn view(&self) -> Element<'_, Message> {
        let panes = self
            .layout
            .view(|_, pane, _| match pane {
                layout::PaneContent::Editor => {
                    let editors = column![
                        self.uniforms.view().map(Message::Uniforms),
                        self.document.view().map(Message::Document),
                    ];

                    (container(editors).into(), None)
                }
                layout::PaneContent::Viewer => (
                    self.viewer.view().into(),
                    self.viewer
                        .error()
                        .map(|error| format!("Shader error: {error}")),
                ),
            })
            .on_drag(|e| Message::Layout(layout::Message::Dragged(e)))
            .on_resize(10, |e| Message::Layout(layout::Message::Resized(e)));

        let mut document = self.document.label().to_owned();
        if self.is_dirty() {
            document.push_str(" •");
        }
        let (location, status) = match &self.mode {
            Mode::Project(_) => (document, None),
            Mode::Folder(state) => (format!("{} · {document}", state.name()), state.status()),
        };
        let title = [Some(location.as_str()), self.notice.as_deref()]
            .into_iter()
            .chain([self.document.failure(), status])
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
        // Equal-width sides keep the title centered whatever the menu and status measure.
        let header = row![
            container(menu_icon()).width(Fill),
            text(title),
            container(text(self.document.status(&self.analyzer)).size(theme::SMALL))
                .width(Fill)
                .align_right(Fill),
        ]
        .align_y(Center)
        .padding([0, 10]);

        let panes = container(panes).width(Length::Fill).height(Length::Fill);
        let body: Element<'_, Message> = match &self.mode {
            Mode::Project(_) => panes.into(),
            Mode::Folder(state) => {
                row![state.view(&self.document).map(Message::Folder), panes].into()
            }
        };
        let content = column![header, body];
        // The library entry that is open, which the library mustn't rename or delete.
        let current = match &self.mode {
            Mode::Folder(state) => state.handle().library_id(),
            Mode::Project(state) => state.file().and_then(file::Name::library_id),
        };

        // The content keeps its place in the widget tree whether a modal is open or not, so
        // opening one doesn't reset the editor's document, the combo box or the panes.
        let layer = self.modal.as_ref().map(|layer| match layer {
            Modal::Menu => menu::view(&self.mode, self.settings.editor.find).map(Message::Menu),
            Modal::Settings(state) => state.view(&self.settings).map(Message::Settings),
        });

        stack![content]
            .push(layer.map(|layer| modal(layer, Some(Message::CloseModal))))
            .push(
                self.opener
                    .view(current)
                    .map(|opener| modal(opener.map(Message::Opener), Some(Message::Escape))),
            )
            // Only an answer closes a question.
            .push(
                self.prompt
                    .as_ref()
                    .map(|prompt| modal(prompt.view().map(Message::Prompt), None)),
            )
            .into()
    }

    /// How iced runs the app.
    pub fn settings() -> iced::Settings {
        iced::Settings {
            text_size: theme::BODY.into(),
            ..iced::Settings::default()
        }
    }

    pub fn theme(&self) -> Theme {
        theme::theme()
    }
}

fn menu_icon<'a>() -> Element<'a, Message> {
    const MENU_FONT: Font = Font::new("menu");

    button(text('\u{0e9bd}').font(MENU_FONT))
        .on_press(Message::ShowMenu)
        .into()
}

/// `content` over a dimmed backdrop that swallows input, sending `on_blur` when clicked if there
/// is one.
fn modal<'a>(
    content: impl Into<Element<'a, Message>>,
    on_blur: Option<Message>,
) -> Element<'a, Message> {
    let backdrop = center(opaque(content)).style(|_theme| container::Style {
        background: Some(color!(0x000000, 0.8).into()),
        ..container::Style::default()
    });
    match on_blur {
        Some(on_blur) => opaque(mouse_area(backdrop).on_press(on_blur)),
        None => opaque(backdrop),
    }
}
