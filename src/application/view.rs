use iced::widget::{center, column, container, mouse_area, opaque, row, rule, space, stack, text};
use iced::{Center, Element, Fill, Theme, color};

use super::*;
use crate::control::icon::{self, icon};

const PANEL_WIDTH: f32 = 600.0;

impl Application {
    pub fn view(&self) -> Element<'_, Message> {
        let label = |tab| match tab {
            layout::Tab::Document(id) => {
                let document = self.documents.get(id);
                let name = document.map_or("", document::State::name);
                let is_ambiguous = self
                    .documents
                    .iter()
                    .filter(|document| document.name() == name)
                    .count()
                    > 1;
                let is_main = self.documents.is_main(id);
                layout::Label {
                    glyph: icon::CODE,
                    name,
                    hint: document.map(document::State::label),
                    place: document
                        .and_then(document::State::directory)
                        .filter(|_| is_ambiguous),
                    is_temporary: self.documents.is_temporary(id),
                    is_dirty: self.documents.is_unsaved(id) || (is_main && self.is_project_dirty()),
                    // One shader is the project's anyway.
                    is_main: match self.mode {
                        Mode::Project(_)
                            if self.documents.shaders() > 1
                                && !document.is_some_and(document::State::is_generated) =>
                        {
                            Some(is_main)
                        }
                        Mode::Project(_) | Mode::Folder(_) => None,
                    },
                }
            }
            layout::Tab::Preview => layout::Label {
                glyph: icon::PREVIEW,
                name: "Preview",
                hint: None,
                place: None,
                is_dirty: false,
                is_temporary: false,
                is_main: None,
            },
            layout::Tab::Uniforms => layout::Label {
                glyph: icon::SETTINGS,
                name: "Uniforms",
                hint: None,
                place: None,
                is_dirty: false,
                is_temporary: false,
                is_main: None,
            },
        };
        let body = |tab| match tab {
            layout::Tab::Document(id) => match self.documents.get(id) {
                Some(document) => document
                    .view()
                    .map(move |message| documents::Message::Document(id, message))
                    .map(Message::Documents),
                None => space().into(),
            },
            layout::Tab::Preview => self.viewer.view(),
            layout::Tab::Uniforms => self.uniforms.view().map(Message::Uniforms),
        };
        let empty = || {
            let hint = match self.mode {
                Mode::Folder(_) => "Open a file from the explorer to edit it.",
                Mode::Project(_) => {
                    "The project's shader is closed. View > Main Shader shows it again."
                }
            };
            center(text(hint).style(theme::muted)).padding(16).into()
        };
        let panes = self.layout.view(label, body, empty, Message::Layout);
        let panes = container(panes).width(Fill).height(Fill).style(theme::line);
        let body: Element<'_, Message> = match &self.mode {
            Mode::Project(_) => panes.into(),
            Mode::Folder(state) => {
                let explorer = state.view(&self.documents).map(Message::Folder);
                self.layout.beside(explorer, panes, Message::Layout)
            }
        };
        let content = column![
            container(body).height(Fill),
            line(rule::horizontal(1)),
            self.status(),
        ];
        // The library entry that is open, which the library mustn't rename or delete.
        let current = match &self.mode {
            Mode::Folder(state) => state.handle().library_id(),
            Mode::Project(state) => state.file().and_then(file::Name::library_id),
        };

        // The content keeps its place in the widget tree whether a modal is open or not, so
        // opening one doesn't reset the editor's document, the combo box or the panes.
        let layer = self.modal.as_ref().map(|layer| match layer {
            Modal::Settings(state) => modal(
                state.view(&self.settings).map(Message::Settings),
                Some(Message::CloseModal),
            ),
            Modal::Palette(state) => panel(state.view().map(Message::Palette)),
            Modal::Candidate(state) => {
                let has_time = self.uniforms.clock().is_some();
                panel(state.view(has_time).map(Message::Candidate))
            }
        });

        let layers = [
            layer,
            self.opener
                .view(current)
                .map(|opener| modal(opener.map(Message::Opener), Some(Message::Escape))),
            // Only an answer closes a question.
            self.prompt
                .as_ref()
                .map(|prompt| modal(prompt.view().map(Message::Prompt), None)),
        ];

        // The bar stays above every layer, so the window can be moved while a question is open, but
        // its menus wait.
        let covered = layers.iter().any(Option::is_some);
        let menus = self.menu.view(!covered, |title| self.entries(title));
        // Equal-width parts keep the title centered whatever the menus measure, and a long one off
        // the buttons.
        let header = row![
            container(menus.map(Message::Menu)).width(Fill),
            text(self.title())
                .width(Fill)
                .align_x(Center)
                .wrapping(text::Wrapping::None)
                .ellipsis(text::Ellipsis::Middle),
            container(
                self.titlebar
                    .buttons()
                    .map(|buttons| buttons.map(Message::Titlebar))
            )
            .align_right(Fill),
        ]
        .align_y(Center)
        .padding([2, 4]);
        let header = container(header).style(theme::panel);

        let window = column![
            self.titlebar.bar(header, Message::Titlebar),
            line(rule::horizontal(1)),
            layers
                .into_iter()
                .fold(stack![content], |stack, layer| stack.push(layer)),
        ];
        self.titlebar.frame(window, Message::Titlebar)
    }

    /// What went wrong or needs attention, and what the analyzer found.
    fn status(&self) -> Element<'_, Message> {
        let folder = match &self.mode {
            Mode::Project(_) => None,
            Mode::Folder(state) => state.status(),
        };
        let entry = |message| {
            row![
                icon(icon::WARNING).style(text::warning),
                text(message).size(theme::SMALL),
            ]
            .spacing(4)
            .align_y(Center)
        };
        let notice = self.notice.as_deref().map(|notice| {
            entry(notice).push(icon::button(
                icon::CLOSE,
                "Dismiss",
                Some(Message::DismissNotice),
            ))
        });
        let chord = self.chord.as_ref().map(|chord| {
            text!("{} was pressed. Waiting for the second key…", chord.label()).size(theme::SMALL)
        });
        let messages = column![
            chord,
            notice,
            self.documents.failure().map(entry),
            folder.map(entry),
        ]
        .spacing(4)
        .width(Fill);

        let analyzer = self.documents.active().map(|(_, document)| {
            let status = document.status(&self.analyzer);
            if let Some((errors, warnings)) = document.problems(&self.analyzer) {
                let count = |glyph, count: usize| {
                    row![icon(glyph).size(14), text(count).size(theme::SMALL)]
                        .spacing(4)
                        .align_y(Center)
                };
                icon::hint(
                    row![count(icon::ERROR, errors), count(icon::WARNING, warnings)].spacing(8),
                    status,
                )
            } else {
                text(status).size(theme::SMALL).into()
            }
        });

        container(row![messages].push(analyzer).spacing(16).align_y(Center))
            .padding([4, 8])
            .style(theme::panel)
            .into()
    }

    /// What the app works on and whether it has unsaved changes.
    pub fn title(&self) -> String {
        let folder = match &self.mode {
            Mode::Project(_) => None,
            Mode::Folder(state) => Some(state.name()),
        };
        let document = self
            .documents
            .active()
            .map(|(_, document)| document.label());
        let names = folder.into_iter().chain(document).collect::<Vec<_>>();
        let mark = if self.is_dirty() { " •" } else { "" };
        if names.is_empty() {
            return format!("bulin{mark}");
        }
        format!("{}{mark}", names.join(" · "))
    }

    /// How iced runs the app.
    pub fn settings() -> iced::Settings {
        iced::Settings {
            text_size: theme::BODY.into(),
            // The preview needs wgpu. iced's software renderer would draw everything but the preview.
            backend: iced::Backend::Hardware(iced::backend::Api::Best),
            ..iced::Settings::default()
        }
    }

    pub fn theme(&self) -> Theme {
        theme::theme(self.is_dark())
    }

    /// Whether the window is dark.
    pub(super) fn is_dark(&self) -> bool {
        match self.settings.theme {
            core::settings::Theme::System => self.is_system_dark,
            core::settings::Theme::Light => false,
            core::settings::Theme::Dark => true,
        }
    }
}

/// A line between two parts of the window, as strong as the one between two panes.
fn line<'a>(rule: rule::Rule<'a, Theme>) -> rule::Rule<'a, Theme> {
    rule.style(|theme: &Theme| rule::Style {
        color: theme.palette().background.strong.color,
        ..rule::default(theme)
    })
}

/// `content` at the top, which a click elsewhere closes. The panes stay in sight behind it.
fn panel<'a>(content: Element<'a, Message>) -> Element<'a, Message> {
    let panel = container(content)
        .padding(6)
        .width(Fill.max(PANEL_WIDTH))
        .style(theme::dialog);
    let area = container(opaque(panel))
        .center_x(Fill)
        .height(Fill)
        .padding([4, 16]);
    opaque(mouse_area(area).on_press(Message::CloseModal))
}

/// `content` over a dimmed backdrop that swallows input, sending `on_blur` when clicked if there
/// is one.
fn modal<'a>(
    content: impl Into<Element<'a, Message>>,
    on_blur: Option<Message>,
) -> Element<'a, Message> {
    let backdrop = center(opaque(content))
        .padding(16)
        .style(|_theme| container::Style {
            background: Some(color!(0x000000, 0.5).into()),
            ..container::Style::default()
        });
    match on_blur {
        Some(on_blur) => opaque(mouse_area(backdrop).on_press(on_blur)),
        None => opaque(backdrop),
    }
}
