//! Scrolling just far enough to show a part of a scrollable's content.

use iced::advanced::widget;
use iced::advanced::widget::operation::{Animation, Operation, Outcome, Scrollable, scrollable};
use iced::{Rectangle, Size, Task, Vector};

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

/// Scrolls the scrollable `target` until the container `part` in it shows. It stays
/// where it is when that shows already.
pub fn reveal_part<T: Send + 'static>(target: widget::Id, part: widget::Id) -> Task<T> {
    widget::operate(Find {
        target,
        part,
        view: None,
        found: None,
    })
}

struct Find {
    target: widget::Id,
    part: widget::Id,
    /// Where the scrollable is and how far it is scrolled.
    view: Option<(Rectangle, Vector)>,
    /// Where the part is, as if the scrollable weren't scrolled.
    found: Option<Rectangle>,
}

impl<T: Send + 'static> Operation<T> for Find {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<T>)) {
        operate(self);
    }

    fn container(&mut self, id: Option<&widget::Id>, bounds: Rectangle, _viewport: &Rectangle) {
        if id == Some(&self.part) {
            self.found = Some(bounds);
        }
    }

    fn scrollable(
        &mut self,
        id: Option<&widget::Id>,
        bounds: Rectangle,
        _content: Size,
        translation: Vector,
        _state: &mut dyn Scrollable,
    ) {
        if id == Some(&self.target) {
            self.view = Some((bounds, translation));
        }
    }

    fn finish(&self) -> Outcome<T> {
        let (Some((view, scrolled)), Some(part)) = (self.view, self.found) else {
            return Outcome::None;
        };
        let offset = |scrolled: f32, start: f32, length: f32, shown: f32| {
            let lowest = start + length - shown;
            if scrolled > start {
                Some(start)
            } else {
                (scrolled < lowest).then_some(lowest)
            }
        };
        let x = offset(scrolled.x, part.x - view.x, part.width, view.width);
        let y = offset(scrolled.y, part.y - view.y, part.height, view.height);
        if x.is_none() && y.is_none() {
            return Outcome::None;
        }
        Outcome::Chain(Box::new(scrollable::scroll_to(
            self.target.clone(),
            scrollable::AbsoluteOffset { x, y },
            Animation::Instant,
        )))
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

    #[test]
    fn a_part_is_scrolled_to_in_the_direction_it_is_hidden_in() {
        let asks = |scrolled: Vector, part: Rectangle| {
            let (list, field) = (widget::Id::new("list"), widget::Id::new("field"));
            let mut find = Find {
                target: list.clone(),
                part: field.clone(),
                view: None,
                found: None,
            };
            let view = Rectangle::new(iced::Point::new(10.0, 10.0), Size::new(100.0, 100.0));
            let find: &mut dyn Operation<()> = &mut find;
            let content = Size::new(1000.0, 1000.0);
            find.scrollable(Some(&list), view, content, scrolled, &mut Offset(0.0));
            find.container(Some(&field), part, &view);
            let Outcome::Chain(mut scroll) = find.finish() else {
                return None;
            };
            let mut offset = Offset(scrolled.y);
            scroll.scrollable(Some(&list), view, content, scrolled, &mut offset);
            Some(offset.0)
        };
        let part = |y| Rectangle::new(iced::Point::new(10.0, y), Size::new(50.0, 20.0));

        assert_eq!(asks(Vector::new(0.0, 0.0), part(40.0)), None);
        assert_eq!(asks(Vector::new(0.0, 0.0), part(130.0)), Some(40.0));
        assert_eq!(asks(Vector::new(0.0, 60.0), part(40.0)), Some(30.0));
    }
}
