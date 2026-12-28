//! The window's own bar, edges and buttons, which stand in for the system's so the menus can share
//! their line. On the web the browser has the window, so none of them show.

use iced::mouse::Interaction;
use iced::widget::{column, container, mouse_area, row, space, stack};
use iced::window::{self, Direction};
use iced::{Element, Fill, Length, Subscription, Task, alignment};

use crate::action::Action;
use crate::control::icon;
use crate::theme;

/// Whether bulin draws the bar rather than the system.
pub const DRAWN: bool = cfg!(not(target_arch = "wasm32"));

/// How far from the window's border a press resizes it, in logical pixels.
const EDGE: f32 = 4.0;

/// The size of the corners, which resize in two directions.
const CORNER: f32 = 2.0 * EDGE;

#[derive(Debug, Default)]
pub struct State {
    /// Whether the bar is pressed, which moves the window once the cursor moves. Moving it right
    /// away would hand the cursor to the system, and a double click would never arrive.
    pressed: bool,
    maximized: bool,
}

#[derive(Debug, Clone)]
pub enum Message {
    Pressed,
    Released,
    Dragged,
    ShowSystemMenu,
    Minimize,
    ToggleMaximize,
    Close,
    Resize(Direction),
    /// The window opened or has another size, so it may be maximized now or no longer be.
    Resized,
    Maximized(bool),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Instruction {
    /// The user asked to close the window.
    Close,
}

impl State {
    pub fn update(&mut self, message: Message) -> Action<Instruction, Message> {
        let pressed = std::mem::take(&mut self.pressed);
        let window = window::latest();
        Action::task(match message {
            Message::Pressed => {
                self.pressed = true;
                Task::none()
            }
            Message::Released => Task::none(),
            // The cursor can move again before the view stops asking for it.
            Message::Dragged if !pressed => Task::none(),
            Message::Dragged => window.and_then(window::drag),
            Message::ShowSystemMenu => window.and_then(window::show_system_menu),
            Message::Minimize => window.and_then(|id| window::minimize(id, true)),
            Message::ToggleMaximize => window.and_then(window::toggle_maximize),
            Message::Close => return Action::instruction(Instruction::Close),
            Message::Resize(direction) => {
                window.and_then(move |id| window::drag_resize(id, direction))
            }
            Message::Resized => {
                self.pressed = pressed;
                window
                    .and_then(window::is_maximized)
                    .map(Message::Maximized)
            }
            Message::Maximized(maximized) => {
                self.pressed = pressed;
                self.maximized = maximized;
                Task::none()
            }
        })
    }

    pub fn subscription(&self) -> Subscription<Message> {
        if !DRAWN {
            return Subscription::none();
        }
        window::events().filter_map(|(_, event)| match event {
            window::Event::Opened { .. } | window::Event::Resized(_) => Some(Message::Resized),
            _ => None,
        })
    }

    /// The buttons that minimize, maximize and close the window.
    pub fn buttons(&self) -> Option<Element<'_, Message>> {
        let (glyph, tip) = if self.maximized {
            (icon::WINDOW_RESTORE, "Restore")
        } else {
            (icon::WINDOW_MAXIMIZE, "Maximize")
        };
        DRAWN.then(|| {
            row![
                icon::button(icon::WINDOW_MINIMIZE, "Minimize", Some(Message::Minimize)),
                icon::button(glyph, tip, Some(Message::ToggleMaximize)),
                icon::button(icon::WINDOW_CLOSE, "Close", Some(Message::Close)),
            ]
            .spacing(4)
            .into()
        })
    }

    /// `content` as the window's bar: dragging it moves the window, and a double click maximizes
    /// it.
    pub fn bar<'a, M: Clone + 'a>(
        &self,
        content: impl Into<Element<'a, M>>,
        on_message: impl Fn(Message) -> M + 'a,
    ) -> Element<'a, M> {
        if !DRAWN {
            return content.into();
        }
        let area = mouse_area(content)
            .on_press(on_message(Message::Pressed))
            .on_release(on_message(Message::Released))
            .on_double_click(on_message(Message::ToggleMaximize))
            .on_right_press(on_message(Message::ShowSystemMenu));
        if self.pressed {
            // A fast drag can leave the bar with its first move.
            area.on_exit(on_message(Message::Dragged))
                .on_move(move |_| on_message(Message::Dragged))
                .into()
        } else {
            area.into()
        }
    }

    /// `content` as all of the window, with a border whose edges and corners resize it.
    pub fn frame<'a, M: Clone + 'a>(
        &self,
        content: impl Into<Element<'a, M>>,
        on_message: impl Fn(Message) -> M + 'a,
    ) -> Element<'a, M> {
        // A maximized window has no edges to drag.
        let framed = DRAWN && !self.maximized;
        let edges = framed.then(|| {
            let edge = |width: Length, height: Length, direction| {
                let interaction = match direction {
                    Direction::North | Direction::South => Interaction::ResizingVertically,
                    Direction::East | Direction::West => Interaction::ResizingHorizontally,
                    Direction::NorthEast | Direction::SouthWest => {
                        Interaction::ResizingDiagonallyUp
                    }
                    Direction::NorthWest | Direction::SouthEast => {
                        Interaction::ResizingDiagonallyDown
                    }
                };
                mouse_area(space().width(width).height(height))
                    .on_press(on_message(Message::Resize(direction)))
                    .interaction(interaction)
            };
            let (thin, corner) = (EDGE.into(), CORNER.into());
            column![
                row![
                    edge(corner, corner, Direction::NorthWest),
                    edge(Fill, thin, Direction::North),
                    edge(corner, corner, Direction::NorthEast),
                ],
                row![
                    edge(thin, Fill, Direction::West),
                    space::horizontal(),
                    edge(thin, Fill, Direction::East),
                ]
                .height(Fill),
                row![
                    edge(corner, corner, Direction::SouthWest),
                    edge(Fill, thin, Direction::South),
                    edge(corner, corner, Direction::SouthEast),
                ]
                .align_y(alignment::Vertical::Bottom),
            ]
        });
        let content = container(content)
            .padding(if framed { 1 } else { 0 })
            .style(theme::line);
        stack![content].push(edges).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_moves_the_window_once() {
        let mut state = State::default();
        assert_eq!(state.update(Message::Dragged).task.units(), 0);

        let _ = state.update(Message::Pressed);
        assert!(state.update(Message::Dragged).task.units() > 0);
        assert_eq!(state.update(Message::Dragged).task.units(), 0);
    }

    #[test]
    fn a_double_click_does_not_move_the_window() {
        let mut state = State::default();
        let _ = state.update(Message::Pressed);
        let _ = state.update(Message::Released);
        let _ = state.update(Message::Pressed);
        let _ = state.update(Message::ToggleMaximize);

        assert_eq!(state.update(Message::Dragged).task.units(), 0);
    }
}
