//! Moving a tab between panes: what it is picked up by and where it can be dropped.

use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Layout, Shell, Widget, layout, overlay, renderer};
use iced::widget::pane_grid::{Edge, Pane, Region, Target};
use iced::{
    Element, Event, Length, Point, Rectangle, Size, Theme, Vector, border, keyboard, mouse,
};

/// How far the cursor moves before a press becomes a drag, in logical pixels.
const THRESHOLD: f32 = 5.0;

/// How close to the edge of all panes a tab lands next to all of them, in logical pixels.
const OUTER: f32 = 12.0;

/// How much of a pane at each side splits it, as a share of its size.
const SIDE: f32 = 0.25;

/// The width of the mark between two tabs where one would land.
const MARK: f32 = 2.0;

/// Content that can be picked up, and that another one can be dropped before or behind.
pub struct Grip<'a, Message, Renderer> {
    content: Element<'a, Message, Theme, Renderer>,
    on_grab: Message,
    /// What dropping on it sends, given whether it lands behind, while something is dragged.
    on_drop: Option<Box<dyn Fn(bool) -> Message + 'a>>,
}

/// A [`Grip`] around `content` that sends `on_grab` once the user drags it, and `on_drop` when
/// something else is dropped on it.
pub fn grip<'a, Message, Renderer>(
    content: impl Into<Element<'a, Message, Theme, Renderer>>,
    on_grab: Message,
    on_drop: Option<impl Fn(bool) -> Message + 'a>,
) -> Grip<'a, Message, Renderer> {
    Grip {
        content: content.into(),
        on_grab,
        on_drop: on_drop.map(|on_drop| Box::new(on_drop) as _),
    }
}

/// Where the press started that may become a drag.
#[derive(Default)]
struct Pressed(Option<Point>);

/// Whether `cursor` is over the right half of `bounds`, if it is over them at all.
fn is_behind(bounds: Rectangle, cursor: mouse::Cursor) -> Option<bool> {
    cursor
        .position_over(bounds)
        .map(|position| position.x > bounds.center_x())
}

impl<Message, Renderer> Widget<Message, Theme, Renderer> for Grip<'_, Message, Renderer>
where
    Message: Clone,
    Renderer: renderer::Renderer,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Pressed>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Pressed::default())
    }

    fn diff(&mut self, tree: &mut Tree) {
        tree.diff_children(&mut [self.content.as_widget_mut()]);
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &layout::Limits) {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits);
        tree.size = tree.children[0].size;
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout,
        viewport: &Rectangle,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content.as_widget_mut().operate(
            &mut tree.children[0],
            layout,
            viewport,
            renderer,
            operation,
        );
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
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            shell,
            viewport,
        );

        let bounds = layout.bounds();
        let pressed = tree.state.downcast_mut::<Pressed>();
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                pressed.0 = cursor.position_over(bounds);
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if let Some(origin) = pressed.0
                    && cursor
                        .observe()
                        .position()
                        .is_some_and(|position| position.distance(origin) > THRESHOLD)
                {
                    pressed.0 = None;
                    shell.publish(self.on_grab.clone());
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                pressed.0 = None;
                if let Some(on_drop) = &self.on_drop
                    && let Some(behind) = is_behind(bounds, cursor)
                {
                    shell.publish(on_drop(behind));
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::CursorLeft) => pressed.0 = None,
            _ => {}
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
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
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
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );

        let bounds = layout.bounds();
        if self.on_drop.is_some()
            && let Some(behind) = is_behind(bounds, cursor)
            && let Some(clip) = bounds.intersection(viewport)
        {
            let mark = Rectangle {
                x: if behind {
                    bounds.x + bounds.width - MARK
                } else {
                    bounds.x
                },
                width: MARK,
                ..bounds
            };
            renderer.with_layer(clip, |renderer| {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: mark,
                        ..renderer::Quad::default()
                    },
                    theme.palette().primary.base.color,
                );
            });
        }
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
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
            window,
        )
    }
}

impl<'a, Message, Renderer> From<Grip<'a, Message, Renderer>>
    for Element<'a, Message, Theme, Renderer>
where
    Message: Clone + 'a,
    Renderer: renderer::Renderer + 'a,
{
    fn from(grip: Grip<'a, Message, Renderer>) -> Self {
        Element::new(grip)
    }
}

/// Where a dragged tab lands.
#[derive(Debug, Clone, Copy)]
pub enum Place {
    /// Behind the tabs of this pane.
    Strip(Pane),
    /// In a pane, or next to one or all of them.
    Panes(Target),
}

/// Where each pane is, for the size of all of them.
type Regions<'a> = Box<dyn Fn(Size) -> Vec<(Pane, Rectangle)> + 'a>;

/// The panes, which show where a tab lands while one is dragged over them.
pub struct Dock<'a, Message, Renderer> {
    panes: Element<'a, Message, Theme, Renderer>,
    regions: Regions<'a>,
    /// The height of the tabs at the top of each pane.
    strip: f32,
    /// What dropping the tab sends, `None` for giving up, while one is dragged.
    on_drop: Option<Box<dyn Fn(Option<Place>) -> Message + 'a>>,
}

/// A [`Dock`] around `panes`, each at its place of `regions` with a `strip` of tabs above it.
pub fn dock<'a, Message, Renderer>(
    panes: impl Into<Element<'a, Message, Theme, Renderer>>,
    regions: impl Fn(Size) -> Vec<(Pane, Rectangle)> + 'a,
    strip: f32,
    on_drop: Option<impl Fn(Option<Place>) -> Message + 'a>,
) -> Dock<'a, Message, Renderer> {
    Dock {
        panes: panes.into(),
        regions: Box::new(regions),
        strip,
        on_drop: on_drop.map(|on_drop| Box::new(on_drop) as _),
    }
}

/// Where a tab dropped at `cursor` lands among panes of `size` in all, and the part it would take.
fn place(
    regions: &[(Pane, Rectangle)],
    size: Size,
    strip: f32,
    cursor: Point,
) -> Option<(Place, Rectangle)> {
    let (pane, region) = regions.iter().find(|(_, region)| region.contains(cursor))?;
    if cursor.y < region.y + strip {
        let tabs = Rectangle {
            height: strip,
            ..*region
        };
        return Some((Place::Strip(*pane), tabs));
    }

    // The top belongs to the tabs. A single pane has no others to land next to.
    let outer = [
        (cursor.x, Edge::Left),
        (size.width - cursor.x, Edge::Right),
        (size.height - cursor.y, Edge::Bottom),
    ];
    if regions.len() > 1
        && let Some((_, edge)) = outer.into_iter().find(|(distance, _)| *distance < OUTER)
    {
        let all = Rectangle::with_size(size);
        return Some((Place::Panes(Target::Edge(edge)), half(all, edge)));
    }

    let body = Rectangle {
        y: region.y + strip,
        height: region.height - strip,
        ..*region
    };
    let (x, y) = (
        (cursor.x - body.x) / body.width,
        (cursor.y - body.y) / body.height,
    );
    let (distance, edge) = [
        (x, Edge::Left),
        (1.0 - x, Edge::Right),
        (y, Edge::Top),
        (1.0 - y, Edge::Bottom),
    ]
    .into_iter()
    .min_by(|(a, _), (b, _)| a.total_cmp(b))?;
    Some(if distance < SIDE {
        (
            Place::Panes(Target::Pane(*pane, Region::Edge(edge))),
            half(*region, edge),
        )
    } else {
        (Place::Panes(Target::Pane(*pane, Region::Center)), *region)
    })
}

/// The half of `bounds` at `edge`.
fn half(bounds: Rectangle, edge: Edge) -> Rectangle {
    let (width, height) = (bounds.width / 2.0, bounds.height / 2.0);
    match edge {
        Edge::Left => Rectangle { width, ..bounds },
        Edge::Right => Rectangle {
            x: bounds.x + width,
            width,
            ..bounds
        },
        Edge::Top => Rectangle { height, ..bounds },
        Edge::Bottom => Rectangle {
            y: bounds.y + height,
            height,
            ..bounds
        },
    }
}

impl<Message, Renderer> Dock<'_, Message, Renderer> {
    /// Where a tab dropped at `cursor` lands, and the part of `bounds` it would take.
    fn place(&self, bounds: Rectangle, cursor: mouse::Cursor) -> Option<(Place, Rectangle)> {
        let position = cursor.position_in(bounds)?;
        let size = bounds.size();
        let (place, region) = place(&(self.regions)(size), size, self.strip, position)?;
        Some((place, region + Vector::new(bounds.x, bounds.y)))
    }
}

impl<Message, Renderer> Widget<Message, Theme, Renderer> for Dock<'_, Message, Renderer>
where
    Renderer: renderer::Renderer,
{
    fn diff(&mut self, tree: &mut Tree) {
        tree.diff_children(&mut [self.panes.as_widget_mut()]);
    }

    fn size(&self) -> Size<Length> {
        self.panes.as_widget().size()
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &layout::Limits) {
        self.panes
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits);
        tree.size = tree.children[0].size;
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout,
        viewport: &Rectangle,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.panes.as_widget_mut().operate(
            &mut tree.children[0],
            layout,
            viewport,
            renderer,
            operation,
        );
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
        let place = self.place(layout.bounds(), cursor);
        // What a pane shows doesn't react to a tab passing over it, but the tabs do.
        let below = match (&self.on_drop, &place) {
            (Some(_), Some((Place::Panes(_), _)) | None) => mouse::Cursor::Unavailable,
            (Some(_), Some((Place::Strip(_), _))) | (None, _) => cursor,
        };
        self.panes.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            below,
            renderer,
            shell,
            viewport,
        );

        let Some(on_drop) = &self.on_drop else {
            return;
        };
        match event {
            Event::Mouse(mouse::Event::CursorMoved { .. }) => shell.request_redraw(),
            // A tab the cursor is over took the drop.
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
                if shell.is_event_captured() => {}
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                shell.publish(on_drop(place.map(|(place, _)| place)));
                shell.capture_event();
            }
            // On the web, a release outside the canvas never arrives.
            Event::Mouse(mouse::Event::CursorLeft | mouse::Event::ButtonPressed(_))
            | Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(keyboard::key::Named::Escape),
                ..
            }) => shell.publish(on_drop(None)),
            _ => {}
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
        if self.on_drop.is_some() {
            return mouse::Interaction::Grabbing;
        }
        self.panes.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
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
        self.panes.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );

        let bounds = layout.bounds();
        if self.on_drop.is_some()
            && let Some((_, region)) = self.place(bounds, cursor)
        {
            let primary = theme.palette().primary.base.color;
            // Above the panes, which draw in layers of their own.
            renderer.with_layer(bounds, |renderer| {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: region,
                        border: border::color(primary).width(1),
                        ..renderer::Quad::default()
                    },
                    primary.scale_alpha(0.2),
                );
            });
        }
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
        self.panes.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
            window,
        )
    }
}

impl<'a, Message, Renderer> From<Dock<'a, Message, Renderer>>
    for Element<'a, Message, Theme, Renderer>
where
    Message: 'a,
    Renderer: renderer::Renderer + 'a,
{
    fn from(dock: Dock<'a, Message, Renderer>) -> Self {
        Element::new(dock)
    }
}

#[cfg(test)]
mod tests {
    use iced::widget::pane_grid::{Axis, State};

    use super::*;

    /// Where a tab dropped at `x`, `y` lands among two panes side by side, 1000 by 500 in all.
    fn at(x: f32, y: f32) -> String {
        let (mut panes, left) = State::new(());
        let (right, _) = panes.split(Axis::Vertical, left, ()).unwrap();
        let size = Size::new(1000.0, 500.0);
        let regions: Vec<_> = panes
            .layout()
            .pane_regions(0.0, 0.0, size)
            .into_iter()
            .collect();

        let (place, _) = place(&regions, size, 28.0, Point::new(x, y)).unwrap();
        format!("{place:?}")
            .replace(&format!("{left:?}"), "left")
            .replace(&format!("{right:?}"), "right")
    }

    #[test]
    fn a_tab_lands_where_the_cursor_is() {
        assert_eq!(at(250.0, 10.0), "Strip(left)");
        assert_eq!(at(2.0, 10.0), "Strip(left)");
        assert_eq!(at(750.0, 260.0), "Panes(Pane(right, Center))");
        assert_eq!(at(530.0, 260.0), "Panes(Pane(right, Edge(Left)))");
        assert_eq!(at(480.0, 260.0), "Panes(Pane(left, Edge(Right)))");
        assert_eq!(at(250.0, 40.0), "Panes(Pane(left, Edge(Top)))");
        assert_eq!(at(250.0, 480.0), "Panes(Pane(left, Edge(Bottom)))");
        assert_eq!(at(3.0, 260.0), "Panes(Edge(Left))");
        assert_eq!(at(997.0, 260.0), "Panes(Edge(Right))");
        assert_eq!(at(250.0, 495.0), "Panes(Edge(Bottom))");
    }

    #[test]
    fn nothing_lands_outside_the_panes() {
        let size = Size::new(1000.0, 500.0);
        assert!(place(&[], size, 28.0, Point::new(1.0, 1.0)).is_none());
    }
}
