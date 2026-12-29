//! The controls and ticking for the built-in `time` uniform.

use iced::time::Instant;
use iced::widget::{row, text};
use iced::{Center, Element, Fill, FillPortion, Subscription, window};

use crate::control::icon;
use crate::core::Clock;

#[derive(Debug, Clone)]
pub enum Message {
    Toggle,
    Reset,
    Tick(Instant),
}

/// What a clock message did, so the uniforms can tell edits from ticks.
pub enum Instruction {
    /// The user paused, started or reset the clock.
    Edited,
    /// Time passed on a running clock.
    Ticked,
}

pub struct State {
    clock: Clock,
    /// When the previous tick arrived; ticks advance the clock by the time between them.
    last_tick: Option<Instant>,
}

impl State {
    pub fn new() -> Self {
        Self::from(Clock::started())
    }

    pub fn update(&mut self, message: Message) -> Instruction {
        match message {
            Message::Toggle => {
                self.toggle();
                Instruction::Edited
            }
            Message::Reset => {
                self.reset();
                Instruction::Edited
            }
            Message::Tick(now) => {
                if let Some(last_tick) = self.last_tick {
                    self.clock.advance(now - last_tick);
                }
                self.last_tick = Some(now);
                Instruction::Ticked
            }
        }
    }

    pub fn toggle(&mut self) {
        self.clock.toggle();
        self.last_tick = None;
    }

    pub fn reset(&mut self) {
        self.clock.reset();
    }

    pub fn view(&self) -> Element<'_, Message> {
        let (glyph, tip) = if self.clock.is_running() {
            (icon::PAUSE, "Pause")
        } else {
            (icon::PLAY, "Start")
        };
        row![
            text("time").width(FillPortion(1)),
            row![
                text!("{:.2} s", self.clock.seconds()).width(Fill),
                icon::button(glyph, tip, Some(Message::Toggle)),
                icon::button(icon::RESTART, "Reset to zero", Some(Message::Reset)),
            ]
            .align_y(Center)
            .width(FillPortion(3)),
        ]
        .spacing(8)
        .align_y(Center)
        .into()
    }

    /// Ticks once per frame while the clock runs. A hidden window may draw no frames, and the
    /// first tick after that makes up for the whole gap.
    pub fn subscription(&self) -> Subscription<Message> {
        if self.clock.is_running() {
            window::frames().map(Message::Tick)
        } else {
            Subscription::none()
        }
    }

    pub fn seconds(&self) -> f32 {
        self.clock.seconds()
    }

    pub fn clock(&self) -> Clock {
        self.clock
    }
}

impl From<Clock> for State {
    fn from(clock: Clock) -> Self {
        Self {
            clock,
            last_tick: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_running_clock_advances_by_the_time_between_ticks() {
        let mut state = State::new();
        let start = Instant::now();

        for (at, seconds) in [(0, 0.0), (250, 0.25), (375, 0.375), (60_000, 60.0)] {
            state.update(Message::Tick(start + Duration::from_millis(at)));
            assert_eq!(state.seconds(), seconds, "{at} ms after the first tick");
        }
    }

    #[test]
    fn a_pause_adds_no_time() {
        let mut state = State::new();
        let start = Instant::now();
        let tick = |seconds| Message::Tick(start + Duration::from_secs(seconds));

        state.update(tick(0));
        state.update(tick(1));
        state.update(Message::Toggle);
        // A tick already on its way when the clock was paused still arrives.
        state.update(tick(2));
        assert_eq!(state.seconds(), 1.0);

        state.update(Message::Toggle);
        state.update(tick(10));
        assert_eq!(state.seconds(), 1.0);
        state.update(tick(11));
        assert_eq!(state.seconds(), 2.0);
    }
}
