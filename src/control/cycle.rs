//! Walking a few text inputs with Tab.

use iced::Rectangle;
use iced::advanced::widget;
use iced::advanced::widget::operation::{self, Focusable, Operation, Outcome};

/// Focuses the input after the focused one, or the one before it with `is_back`, going around at
/// the end. It passes over `skipped`, and does nothing while no other input is focused.
///
/// Unlike iced's `focus_next`, it takes no focus that is elsewhere, so an
/// [`operation::scope`] around it keeps the focus of the rest of the window.
pub fn cycle<T: Send + 'static>(skipped: widget::Id, is_back: bool) -> impl Operation<T> {
    let find = Find {
        skipped: skipped.clone(),
        count: 0,
        focused: None,
    };
    operation::then(find, move |(count, focused)| Move {
        skipped: skipped.clone(),
        from: focused,
        to: (focused + if is_back { count - 1 } else { 1 }) % count,
        current: 0,
    })
}

/// Counts the inputs and finds the focused one.
struct Find {
    skipped: widget::Id,
    count: usize,
    focused: Option<usize>,
}

impl Operation<(usize, usize)> for Find {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<(usize, usize)>)) {
        operate(self);
    }

    fn focusable(
        &mut self,
        id: Option<&widget::Id>,
        _bounds: Rectangle,
        state: &mut dyn Focusable,
    ) {
        if id == Some(&self.skipped) {
            return;
        }
        if state.is_focused() {
            self.focused = Some(self.count);
        }
        self.count += 1;
    }

    fn finish(&self) -> Outcome<(usize, usize)> {
        match self.focused {
            Some(focused) => Outcome::Some((self.count, focused)),
            None => Outcome::None,
        }
    }
}

struct Move {
    skipped: widget::Id,
    from: usize,
    to: usize,
    current: usize,
}

impl<T> Operation<T> for Move {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<T>)) {
        operate(self);
    }

    fn focusable(
        &mut self,
        id: Option<&widget::Id>,
        _bounds: Rectangle,
        state: &mut dyn Focusable,
    ) {
        if id == Some(&self.skipped) {
            return;
        }
        if self.current == self.to {
            state.focus();
        } else if self.current == self.from {
            state.unfocus();
        }
        self.current += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Input(bool);

    impl Focusable for Input {
        fn is_focused(&self) -> bool {
            self.0
        }

        fn focus(&mut self) {
            self.0 = true;
        }

        fn unfocus(&mut self) {
            self.0 = false;
        }
    }

    /// Which of an editor and two inputs behind it are focused after a Tab.
    fn after(focused: [bool; 3], is_back: bool) -> [bool; 3] {
        let editor = widget::Id::new("editor");
        let mut inputs = focused.map(Input);
        let mut operation: Box<dyn Operation<()>> = Box::new(cycle(editor.clone(), is_back));
        loop {
            for (index, input) in inputs.iter_mut().enumerate() {
                let id = (index == 0).then_some(&editor);
                operation.focusable(id, Rectangle::default(), input);
            }
            match operation.finish() {
                Outcome::Chain(next) => operation = next,
                Outcome::Some(()) | Outcome::None => return inputs.map(|input| input.0),
            }
        }
    }

    #[test]
    fn it_goes_around_the_inputs_and_passes_over_the_editor() {
        let (first, second) = ([false, true, false], [false, false, true]);
        assert_eq!(after(first, false), second);
        assert_eq!(after(second, false), first);
        assert_eq!(after(first, true), second);
        assert_eq!(after(second, true), first);
    }

    #[test]
    fn it_takes_no_focus_that_is_elsewhere() {
        assert_eq!(after([false; 3], false), [false; 3]);
        assert_eq!(after([true, false, false], true), [true, false, false]);
    }
}
