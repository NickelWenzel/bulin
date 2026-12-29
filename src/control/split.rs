//! Two parts side by side, with a line between them that a drag moves. The left part collapses when
//! the line gets close to its edge.

use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Layout, Shell, Widget, layout, overlay, renderer};
use iced::{Element, Event, Fill, Length, Point, Rectangle, Size, Theme, Vector, mouse, window};

/// The width of the line, in logical pixels.
const LINE: f32 = 1.0;

/// How far left of the line the cursor can grab it. It is less than on the right, where no
/// scrollbar is.
const LEFT: f32 = 2.0;

/// How far right of the line the cursor can grab it.
const RIGHT: f32 = 6.0;

/// Shows a left part of a width the user can drag and a right part that takes the rest.
pub struct Split<'a, Message, Renderer> {
    parts: [Element<'a, Message, Theme, Renderer>; 2],
    /// The width of the left part, or `None` while it is collapsed.
    width: Option<f32>,
    /// The smallest width of each part.
    min: [f32; 2],
    on_resize: Box<dyn Fn(Option<f32>) -> Message + 'a>,
    /// Whether the line shows that it can be dragged, once drawn.
    highlighted: Option<bool>,
}

/// A [`Split`] with `left` as wide as `width`, as far as `min` leaves room for both, or collapsed
/// without one. It sends `on_resize` with each width a drag reaches, `None` collapsing it.
pub fn split<'a, Message, Renderer>(
    left: impl Into<Element<'a, Message, Theme, Renderer>>,
    right: impl Into<Element<'a, Message, Theme, Renderer>>,
    width: Option<f32>,
    min: [f32; 2],
    on_resize: impl Fn(Option<f32>) -> Message + 'a,
) -> Split<'a, Message, Renderer> {
    Split {
        parts: [left.into(), right.into()],
        width,
        min,
        on_resize: Box::new(on_resize),
        highlighted: None,
    }
}

/// How far right of the left part's edge the cursor grabbed the line, while it drags it.
#[derive(Default)]
struct State(Option<f32>);

/// The width of the left part when `width` is asked for and both parts share `total`. The left one
/// gives way when there isn't room for both.
fn clamp(width: f32, [left, right]: [f32; 2], total: f32) -> f32 {
    width.max(left).min(total - LINE - right).max(0.0)
}

/// The width of the left part when a drag asks for `width`, as [`clamp`] does, or `None` when that
/// is less than half of its smallest one.
fn snap(width: f32, min: [f32; 2], total: f32) -> Option<f32> {
    (width >= min[0] / 2.0).then(|| clamp(width, min, total))
}

impl<Message, Renderer> Split<'_, Message, Renderer> {
    /// The line in a split with these `bounds`. It is at the left edge while the left part is
    /// collapsed.
    fn line(&self, bounds: Rectangle) -> Rectangle {
        let left = self
            .width
            .map_or(0.0, |width| clamp(width, self.min, bounds.width));
        Rectangle {
            x: bounds.x + left,
            width: LINE,
            ..bounds
        }
    }

    /// Whether the line is being dragged, or would be by a press at `cursor`.
    fn is_grabbed(&self, state: &State, bounds: Rectangle, cursor: mouse::Cursor) -> bool {
        let line = self.line(bounds);
        state.0.is_some()
            || cursor.is_over(Rectangle {
                x: line.x - LEFT,
                width: LEFT + LINE + RIGHT,
                ..line
            })
    }
}

impl<Message, Renderer> Widget<Message, Theme, Renderer> for Split<'_, Message, Renderer>
where
    Renderer: renderer::Renderer,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn diff(&mut self, tree: &mut Tree) {
        tree.diff_children(&mut self.parts);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Fill, Fill)
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &layout::Limits) {
        let size = limits.max;
        let (left, start) = match self.width {
            Some(width) => {
                let left = clamp(width, self.min, size.width);
                (left, left + LINE)
            }
            // Nothing shows of the left part, but it keeps how far it is scrolled.
            None => (self.min[0], 0.0),
        };
        let places = [(0.0, left), (start, (size.width - start).max(0.0))];

        for ((part, tree), (x, width)) in self.parts.iter_mut().zip(&mut tree.children).zip(places)
        {
            let limits = layout::Limits::new(Size::ZERO, Size::new(width, size.height));
            part.as_widget_mut().layout(tree, renderer, &limits);
            tree.translation = Vector::new(x, 0.0);
        }
        tree.size = size;
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout,
        viewport: &Rectangle,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.container(None, layout.bounds(), viewport);
        operation.traverse(&mut |operation| {
            for (part, (layout, tree)) in self
                .parts
                .iter_mut()
                .zip(layout.iter_mut(&mut tree.children))
            {
                part.as_widget_mut()
                    .operate(tree, layout, viewport, renderer, operation);
            }
        });
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let state = tree.state.downcast_mut::<State>();
        let grabbed = self.is_grabbed(state, bounds, cursor);

        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) if grabbed => {
                if let Some(Point { x, .. }) = cursor.position() {
                    state.0 = Some(x - self.line(bounds).x);
                }
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if let Some(offset) = state.0
                    && let Some(Point { x, .. }) = cursor.observe().position()
                {
                    let width = snap(x - offset - bounds.x, self.min, bounds.width);
                    if width != self.width {
                        shell.publish((self.on_resize)(width));
                    }
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if state.0.take().is_some() {
                    shell.capture_event();
                }
            }
            // On the web, a release outside the canvas never arrives.
            Event::Mouse(mouse::Event::CursorLeft) => state.0 = None,
            _ => {}
        }

        let highlighted = self.is_grabbed(state, bounds, cursor);
        if let Event::Window(window::Event::RedrawRequested(_)) = event {
            self.highlighted = Some(highlighted);
        } else if self.highlighted.is_some_and(|now| now != highlighted) {
            shell.request_redraw();
        }

        if shell.is_event_captured() {
            return;
        }
        // What is below the line's surroundings doesn't react to a cursor that would grab it.
        let cursor = if grabbed { cursor.levitate() } else { cursor };
        for (part, (layout, tree)) in self
            .parts
            .iter_mut()
            .zip(layout.iter_mut(&mut tree.children))
            .skip(usize::from(self.width.is_none()))
        {
            part.as_widget_mut()
                .update(tree, event, layout, cursor, renderer, shell, viewport);
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        if self.is_grabbed(tree.state.downcast_ref(), layout.bounds(), cursor) {
            return mouse::Interaction::ResizingHorizontally;
        }
        self.parts
            .iter()
            .zip(layout.iter(&tree.children))
            .skip(usize::from(self.width.is_none()))
            .map(|(part, (layout, tree))| {
                part.as_widget()
                    .mouse_interaction(tree, layout, cursor, viewport, renderer)
            })
            .max()
            .unwrap_or_default()
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        for (part, (layout, tree)) in self
            .parts
            .iter()
            .zip(layout.iter(&tree.children))
            .skip(usize::from(self.width.is_none()))
        {
            part.as_widget()
                .draw(tree, renderer, theme, style, layout, cursor, viewport);
        }

        let palette = theme.palette();
        let line = self.line(layout.bounds());
        // The same highlight as between two panes.
        let (line, color) = if self.highlighted.unwrap_or(false) {
            let wide = Rectangle { width: 2.0, ..line };
            (wide, palette.primary.base.color)
        } else if self.width.is_none() {
            return;
        } else {
            (line, palette.background.strong.color)
        };
        // Above the parts, which may draw in layers of their own.
        renderer.with_layer(line, |renderer| {
            renderer.fill_quad(
                renderer::Quad {
                    bounds: line,
                    ..renderer::Quad::default()
                },
                color,
            );
        });
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
        window: Size,
    ) -> Vec<overlay::Element<'b, Message, Theme, Renderer>> {
        self.parts
            .iter_mut()
            .zip(layout.iter_mut(&mut tree.children))
            .skip(usize::from(self.width.is_none()))
            .flat_map(|(part, (layout, tree))| {
                part.as_widget_mut()
                    .overlay(tree, layout, renderer, viewport, translation, window)
            })
            .collect()
    }
}

impl<'a, Message, Renderer> From<Split<'a, Message, Renderer>>
    for Element<'a, Message, Theme, Renderer>
where
    Message: 'a,
    Renderer: renderer::Renderer + 'a,
{
    fn from(split: Split<'a, Message, Renderer>) -> Self {
        Element::new(split)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_width_stays_between_the_smallest_parts() {
        let min = [160.0, 240.0];
        assert_eq!(clamp(300.0, min, 1000.0), 300.0);
        assert_eq!(clamp(20.0, min, 1000.0), 160.0);
        assert_eq!(clamp(990.0, min, 1000.0), 759.0);
    }

    #[test]
    fn a_drag_close_to_the_edge_collapses_the_left_part() {
        let min = [160.0, 240.0];
        assert_eq!(snap(300.0, min, 1000.0), Some(300.0));
        assert_eq!(snap(80.0, min, 1000.0), Some(160.0));
        assert_eq!(snap(79.0, min, 1000.0), None);
        assert_eq!(snap(-20.0, min, 1000.0), None);
    }

    #[test]
    fn the_left_part_gives_way_in_a_small_window() {
        let min = [160.0, 240.0];
        assert_eq!(clamp(300.0, min, 341.0), 100.0);
        assert_eq!(clamp(300.0, min, 100.0), 0.0);
    }
}
