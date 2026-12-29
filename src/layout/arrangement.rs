//! The panes and their tabs in a form that can be stored, so a folder or a project comes back with
//! them.

use iced::Task;
use iced::widget::pane_grid::{self, Axis, Configuration};
use serde::{Deserialize, Serialize};

use super::{Group, Message, State};
use crate::control::reveal::reveal_part;
use crate::document::Location;
use crate::documents;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Arrangement {
    panes: Node,
    /// Which pane documents open in, counted in the order of the panes.
    home: usize,
    /// Which pane the user turned to last, counted in the same way.
    focused: usize,
    /// Arrangements stored by older versions lack it.
    #[serde(default)]
    is_sidebar_collapsed: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Node {
    Split {
        /// Whether `a` is left of `b` rather than above it.
        is_vertical: bool,
        ratio: f32,
        a: Box<Node>,
        b: Box<Node>,
    },
    Pane {
        tabs: Vec<Tab>,
        /// The index of the tab that shows.
        shown: usize,
    },
}

/// What a tab shows, named so that it can be found again.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Tab {
    Document(Location),
    /// A document that closes when the next one opens.
    Temporary(Location),
    Preview,
    Uniforms,
}

impl Tab {
    pub fn location(&self) -> Option<&Location> {
        match self {
            Self::Document(location) | Self::Temporary(location) => Some(location),
            Self::Preview | Self::Uniforms => None,
        }
    }
}

impl Arrangement {
    pub fn is_sidebar_collapsed(&self) -> bool {
        self.is_sidebar_collapsed
    }

    /// The tabs of all panes.
    pub fn tabs(&self) -> Vec<&Tab> {
        let mut found = Vec::new();
        let mut ahead = vec![&self.panes];
        while let Some(node) = ahead.pop() {
            match node {
                Node::Split { a, b, .. } => ahead.extend([&**b, &**a]),
                Node::Pane { tabs, .. } => found.extend(tabs),
            }
        }
        found
    }
}

impl State {
    /// The panes as they are. A document `name` has no name for is left out.
    pub fn arrangement(&self, name: impl Fn(documents::Id) -> Option<Tab>) -> Arrangement {
        let order = self.order();
        let index = |wanted| order.iter().position(|pane| *pane == wanted);
        Arrangement {
            panes: self.store(self.panes.layout(), &name),
            home: index(self.home).unwrap_or_default(),
            focused: index(self.focused).unwrap_or_default(),
            is_sidebar_collapsed: self.is_sidebar_collapsed,
        }
    }

    fn store(&self, node: &pane_grid::Node, name: &impl Fn(documents::Id) -> Option<Tab>) -> Node {
        match node {
            pane_grid::Node::Split {
                axis, ratio, a, b, ..
            } => Node::Split {
                is_vertical: *axis == Axis::Vertical,
                ratio: *ratio,
                a: Box::new(self.store(a, name)),
                b: Box::new(self.store(b, name)),
            },
            pane_grid::Node::Pane(pane) => {
                let (tabs, shown) = self
                    .panes
                    .get(*pane)
                    .map_or((&[][..], 0), |group| (group.tabs.as_slice(), group.shown));
                let (tabs, shown) = translate(tabs, shown, |tab| match tab {
                    super::Tab::Document(id) => name(*id),
                    super::Tab::Preview => Some(Tab::Preview),
                    super::Tab::Uniforms => Some(Tab::Uniforms),
                });
                Node::Pane { tabs, shown }
            }
        }
    }

    /// Arranges the panes as `arrangement` says. A document `find` doesn't find is left out, and so
    /// is a pane without tabs. The sidebar stays as it is, since it shows before the documents do.
    pub fn arrange(
        &mut self,
        arrangement: &Arrangement,
        find: impl Fn(&Location) -> Option<documents::Id>,
    ) -> Task<Message> {
        self.panes = pane_grid::State::with_configuration(restore(&arrangement.panes, &find));
        self.menu = None;
        self.dragged = None;

        let order = self.order();
        let pane = |index: usize| {
            *order
                .get(index)
                .or(order.first())
                .expect("invariant: there is always a pane")
        };
        self.home = pane(arrangement.home);
        self.focused = pane(arrangement.focused);
        self.retain(|_| true);

        Task::batch(
            self.panes.iter().filter_map(|(_, group)| {
                Some(reveal_part(group.strip.clone(), group.shown()?.id()))
            }),
        )
    }

    /// The document in front of the focused pane, or of the pane documents open in when that one
    /// shows something else.
    pub fn front(&self) -> Option<documents::Id> {
        [self.focused, self.home].into_iter().find_map(|pane| {
            match self.panes.get(pane)?.shown()? {
                super::Tab::Document(id) => Some(id),
                super::Tab::Preview | super::Tab::Uniforms => None,
            }
        })
    }
}

fn restore(
    node: &Node,
    find: &impl Fn(&Location) -> Option<documents::Id>,
) -> Configuration<Group> {
    match node {
        Node::Split {
            is_vertical,
            ratio,
            a,
            b,
        } => Configuration::Split {
            axis: if *is_vertical {
                Axis::Vertical
            } else {
                Axis::Horizontal
            },
            ratio: ratio.clamp(0.0, 1.0),
            a: Box::new(restore(a, find)),
            b: Box::new(restore(b, find)),
        },
        Node::Pane { tabs, shown } => {
            let (tabs, shown) = translate(tabs, *shown, |tab| match tab {
                Tab::Document(location) | Tab::Temporary(location) => {
                    find(location).map(super::Tab::Document)
                }
                Tab::Preview => Some(super::Tab::Preview),
                Tab::Uniforms => Some(super::Tab::Uniforms),
            });
            Configuration::Pane(Group {
                tabs,
                shown,
                ..Group::new(None)
            })
        }
    }
}

/// `tabs` as `name` calls them, without those it has no name for, and the index of the one that
/// shows. When that one is left out, the next one shows, or the last one.
fn translate<T, U>(tabs: &[T], shown: usize, name: impl Fn(&T) -> Option<U>) -> (Vec<U>, usize) {
    let mut before = 0;
    let mut named = Vec::new();
    for (index, tab) in tabs.iter().enumerate() {
        if let Some(tab) = name(tab) {
            before += usize::from(index < shown);
            named.push(tab);
        }
    }
    let last = named.len().saturating_sub(1);
    (named, before.min(last))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::folder::Path;
    use crate::layout::{Side, Tab as Open};

    fn id(number: u64) -> documents::Id {
        documents::Id::numbered(number)
    }

    fn location(number: u64) -> Location {
        Location::Folder(Path::new(&format!("{number}.wesl")).unwrap())
    }

    /// Names documents 1 to 4 after their number.
    fn name(document: documents::Id) -> Option<Tab> {
        (1..=4)
            .find(|number| id(*number) == document)
            .map(|number| Tab::Document(location(number)))
    }

    fn find(wanted: &Location) -> Option<documents::Id> {
        (1..=4).find(|number| location(*number) == *wanted).map(id)
    }

    /// Documents 1 and 2 on the left, 3 on its own at the right end, and the preview focused.
    fn arranged() -> State {
        let mut state = State::new();
        state.follow(&[id(1), id(2), id(3)]);
        let _ = state.show(Open::Document(id(3)));
        for _ in 0..3 {
            let _ = state.send(Side::Right);
        }
        let _ = state.show(Open::Document(id(1)));
        let _ = state.show(Open::Preview);
        state
    }

    #[test]
    fn an_arrangement_comes_back_as_it_was_stored() {
        let state = arranged();
        let stored = state.arrangement(name);
        let json = serde_json::to_string(&stored).unwrap();
        let read: Arrangement = serde_json::from_str(&json).unwrap();
        assert_eq!(read, stored);

        let mut other = State::new();
        let _ = other.arrange(&read, find);

        assert_eq!(other.arrangement(name), stored);
        assert_eq!(other.panes.len(), 4);
        assert!(other.is_shown(Open::Document(id(1))));
        assert_eq!(other.find(Open::Preview).unwrap().0, other.focused);
        assert_eq!(other.front(), Some(id(1)));
    }

    #[test]
    fn a_pane_goes_with_its_last_document() {
        let stored = arranged().arrangement(name);
        let mut state = State::new();
        let _ = state.arrange(&stored, |location| {
            find(location).filter(|id| *id != self::id(3))
        });

        assert_eq!(state.panes.len(), 3);
        assert!(state.find(Open::Document(id(2))).is_some());
    }

    #[test]
    fn the_documents_pane_stays_when_none_is_found() {
        let stored = arranged().arrangement(name);
        let mut state = State::new();
        let _ = state.arrange(&stored, |_| None);

        assert_eq!(state.panes.len(), 3);
        assert_eq!(state.front(), None);
        state.follow(&[id(4)]);
        assert_eq!(state.front(), Some(id(4)));
    }

    #[test]
    fn leaving_a_tab_out_keeps_the_one_that_shows() {
        let without =
            |left_out: u8| translate(&[1, 2, 3], 1, |tab| (*tab != left_out).then_some(*tab));

        assert_eq!(without(1), (vec![2, 3], 0));
        assert_eq!(without(2), (vec![1, 3], 1));
        assert_eq!(without(3), (vec![1, 2], 1));
        assert_eq!(translate(&[1], 9, |_| None::<u8>), (vec![], 0));
    }
}
