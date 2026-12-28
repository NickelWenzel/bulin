//! Scrolling just far enough to show a part of a scrollable's content.

use iced::advanced::widget;
use iced::advanced::widget::operation::{Animation, Operation, Scrollable, scrollable};
use iced::{Rectangle, Size, Vector};

/// Scrolls the scrollable `target` until the `height` of its content from `top` down shows. It
/// stays where it is when that shows already.
pub fn reveal<T>(target: widget::Id, top: f32, height: f32) -> impl Operation<T> {
    Reveal {
        target,
        top,
        height,
    }
}

struct Reveal {
    target: widget::Id,
    top: f32,
    height: f32,
}

impl<T> Operation<T> for Reveal {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<T>)) {
        operate(self);
    }

    fn scrollable(
        &mut self,
        id: Option<&widget::Id>,
        bounds: Rectangle,
        content: Size,
        translation: Vector,
        state: &mut dyn Scrollable,
    ) {
        if id != Some(&self.target) {
            return;
        }
        let lowest = self.top + self.height - bounds.height;
        let y = if translation.y > self.top {
            self.top
        } else if translation.y < lowest {
            lowest
        } else {
            return;
        };
        // A held arrow key asks again before an animation would end.
        state.scroll_to(
            scrollable::AbsoluteOffset {
                x: None,
                y: Some(y),
            },
            Animation::Instant,
            bounds,
            content,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Offset(f32);

    impl Scrollable for Offset {
        fn snap_to(
            &mut self,
            _offset: scrollable::RelativeOffset<Option<f32>>,
            _animation: Animation,
            _bounds: Rectangle,
            _content: Size,
        ) {
        }

        fn scroll_to(
            &mut self,
            offset: scrollable::AbsoluteOffset<Option<f32>>,
            _animation: Animation,
            _bounds: Rectangle,
            _content: Size,
        ) {
            self.0 = offset.y.unwrap_or(self.0);
        }

        fn scroll_by(
            &mut self,
            _offset: scrollable::AbsoluteOffset,
            _animation: Animation,
            _bounds: Rectangle,
            _content: Size,
        ) {
        }
    }

    #[test]
    fn it_scrolls_no_further_than_needed() {
        let scrolled = |from: f32, top: f32| {
            let id = widget::Id::new("rows");
            let mut offset = Offset(from);
            Operation::<()>::scrollable(
                &mut reveal::<()>(id.clone(), top, 20.0),
                Some(&id),
                Rectangle::with_size(Size::new(100.0, 100.0)),
                Size::new(100.0, 1000.0),
                Vector::new(0.0, from),
                &mut offset,
            );
            offset.0
        };

        assert_eq!(scrolled(200.0, 240.0), 200.0, "it shows already");
        assert_eq!(scrolled(200.0, 180.0), 180.0, "it is above");
        assert_eq!(scrolled(200.0, 300.0), 220.0, "it is below");
    }
}
