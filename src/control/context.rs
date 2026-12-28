//! A menu that opens where the user pressed the right mouse button.

use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Layout, Shell, Widget, layout, overlay, renderer};
use iced::{Element, Event, Length, Point, Rectangle, Size, Theme, Vector, mouse};

use super::popover::Overlay;

/// Content with a menu shown over everything else at the last right press on it, while there is a
/// menu. A press outside the menu or Escape asks for it to close.
pub struct Context<'a, Message, Renderer> {
    content: Element<'a, Message, Theme, Renderer>,
    menu: Option<Element<'a, Message, Theme, Renderer>>,
    on_dismiss: Message,
}

/// A [`Context`] around `content` showing `menu` while it is `Some`, sending `on_dismiss` when the
/// user asks for it to close. What the right press opens is up to `content`, which receives it.
pub fn context<'a, Message, Renderer>(
    content: impl Into<Element<'a, Message, Theme, Renderer>>,
    menu: Option<impl Into<Element<'a, Message, Theme, Renderer>>>,
    on_dismiss: Message,
) -> Context<'a, Message, Renderer> {
    Context {
        content: content.into(),
        menu: menu.map(Into::into),
        on_dismiss,
    }
}

#[derive(Default)]
struct State {
    /// Where the right button was last pressed on the content.
    pressed: Point,
}

// The content is the first child, so its state survives the menu coming and going.
impl<Message, Renderer> Widget<Message, Theme, Renderer> for Context<'_, Message, Renderer>
where
    Message: Clone,
    Renderer: renderer::Renderer,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn diff(&mut self, tree: &mut Tree) {
        match &mut self.menu {
            Some(menu) => {
                tree.diff_children(&mut [self.content.as_widget_mut(), menu.as_widget_mut()]);
            }
            None => tree.diff_children(&mut [self.content.as_widget_mut()]),
        }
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
        if let Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) = event
            && let Some(position) = cursor.position_over(layout.bounds())
        {
            tree.state.downcast_mut::<State>().pressed = position;
        }

        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            shell,
            viewport,
        );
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

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
        window: Size,
    ) -> Vec<overlay::Element<'b, Message, Theme, Renderer>> {
        let pressed = tree.state.downcast_ref::<State>().pressed + translation;
        let mut children = tree.children.iter_mut();
        let Some(content_tree) = children.next() else {
            return Vec::new();
        };
        let mut overlays = self.content.as_widget_mut().overlay(
            content_tree,
            layout,
            renderer,
            viewport,
            translation,
            window,
        );

        if let (Some(menu), Some(tree)) = (&mut self.menu, children.next()) {
            menu.as_widget_mut()
                .layout(tree, renderer, &layout::Limits::new(Size::ZERO, window));
            let position = place(pressed, tree.size, window);

            overlays.push(overlay::Element::new(Box::new(Overlay {
                content: menu,
                layout: Layout::new(tree.size).move_to(position),
                tree,
                // No press is kept from what lies below, so a right press there opens its menu.
                anchor: Rectangle::new(pressed, Size::ZERO),
                window,
                is_submenu: false,
                on_dismiss: &self.on_dismiss,
            })));
        }

        overlays
    }
}

impl<'a, Message, Renderer> From<Context<'a, Message, Renderer>>
    for Element<'a, Message, Theme, Renderer>
where
    Message: Clone + 'a,
    Renderer: renderer::Renderer + 'a,
{
    fn from(context: Context<'a, Message, Renderer>) -> Self {
        Element::new(context)
    }
}

/// Where a menu of `size` opened at `pressed` goes: below and right of it, above it when there's no
/// room below, and never outside `window` while it fits.
fn place(pressed: Point, size: Size, window: Size) -> Point {
    let y = if pressed.y + size.height > window.height {
        pressed.y - size.height
    } else {
        pressed.y
    };
    Point::new(
        pressed.x.min(window.width - size.width).max(0.0),
        y.max(0.0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_menu_stays_in_the_window() {
        let (size, window) = (Size::new(200.0, 100.0), Size::new(800.0, 600.0));
        let at = |x, y| place(Point::new(x, y), size, window);

        assert_eq!(at(50.0, 60.0), Point::new(50.0, 60.0));
        assert_eq!(at(50.0, 550.0), Point::new(50.0, 450.0), "above");
        assert_eq!(at(700.0, 60.0), Point::new(600.0, 60.0));
        assert_eq!(
            place(Point::new(50.0, 80.0), size, Size::new(100.0, 90.0)),
            Point::ORIGIN,
            "a window too small keeps the menu's start in view"
        );
    }
}
