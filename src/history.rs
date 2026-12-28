//! The places the cursor was at before it jumped, for going back and forward through them.

use std::collections::BTreeMap;

use matcha_core::Snapshot;

use crate::core::folder::Path;
use crate::documents::Id;

/// How many lines the cursor has to move at once for a jump. Below that it is still at the same
/// place.
const JUMP: u32 = 10;

/// How many places are remembered.
const LIMIT: usize = 50;

#[derive(Default)]
pub struct State {
    /// The places in the order the user got to them.
    places: Vec<Place>,
    /// Which place the cursor is at.
    current: usize,
    /// Which place the user goes back or forward to until the cursor is there. Its file may have
    /// to be read first, or be gone.
    heading: Option<usize>,
    /// The open documents that have places, as they were when the places were last right.
    seen: BTreeMap<Id, Seen>,
}

/// Where the cursor was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub file: File,
    /// The byte the cursor was at.
    pub offset: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum File {
    Open(Id),
    /// A file that was closed since, which its path opens again.
    Closed(Path),
}

struct Seen {
    path: Option<Path>,
    text: Snapshot,
}

impl State {
    /// Takes in what happened to the documents since the last call. The places move with the edits
    /// around them. Those in a document that closed keep its path, or go when it has none.
    ///
    /// `document` gives the text of an open document and the path that opens it again.
    pub fn follow<'a>(&mut self, document: impl Fn(Id) -> Option<(Option<&'a Path>, Snapshot)>) {
        let mut closed = Vec::new();
        for (id, seen) in &mut self.seen {
            let Some((path, text)) = document(*id) else {
                closed.push(*id);
                continue;
            };
            if seen.path.as_ref() != path {
                seen.path = path.cloned();
            }
            if seen.text.revision() != text.revision() {
                let shift = shift(&seen.text.text(), &text.text());
                self.places
                    .iter_mut()
                    .filter(|place| place.file == File::Open(*id))
                    .for_each(|place| place.offset = shift(place.offset));
                seen.text = text;
            }
        }

        for id in closed {
            let path = self.seen.remove(&id).and_then(|seen| seen.path);
            if let Some(path) = path {
                self.places
                    .iter_mut()
                    .filter(|place| place.file == File::Open(id))
                    .for_each(|place| place.file = File::Closed(path.clone()));
            } else {
                let is_kept = |place: &&Place| place.file != File::Open(id);
                // The place before it takes over for one that goes.
                self.current = self
                    .places
                    .iter()
                    .take(self.current + 1)
                    .filter(is_kept)
                    .count()
                    .saturating_sub(1);
                self.heading = None;
                self.places.retain(|place| is_kept(&place));
            }
        }
    }

    /// Takes in that the cursor is at `offset` in the document `id`, holding `text`, which `path`
    /// opens again. It is a new place when it is in another document or far from the current place,
    /// or when `jumped` says the user went there on purpose. Otherwise the current place moves.
    pub fn observe(
        &mut self,
        id: Id,
        path: Option<&Path>,
        text: Snapshot,
        offset: u32,
        jumped: bool,
    ) {
        if let Some(path) = path {
            self.places
                .iter_mut()
                .filter(|place| matches!(&place.file, File::Closed(closed) if closed == path))
                .for_each(|place| place.file = File::Open(id));
        }
        let is_here = |place: &Place| place.file == File::Open(id);

        if let Some(heading) = self.heading
            && self.places.get(heading).is_some_and(is_here)
        {
            self.current = heading;
            self.heading = None;
        }

        let row = |offset| text.offset_to_point(offset).row;
        match self.places.get_mut(self.current) {
            Some(place)
                if is_here(place)
                    && (place.offset == offset
                        || !jumped && row(place.offset).abs_diff(row(offset)) < JUMP) =>
            {
                place.offset = offset;
            }
            Some(_) | None => {
                self.places.truncate(self.current + 1);
                self.places.push(Place {
                    file: File::Open(id),
                    offset,
                });
                if self.places.len() > LIMIT {
                    self.places.remove(0);
                }
                self.current = self.places.len() - 1;
                self.heading = None;
            }
        }
        self.seen.entry(id).or_insert_with(|| Seen {
            path: path.cloned(),
            text,
        });
    }

    /// Whether there is a place `by` places on, or back when it is negative.
    pub fn leads(&self, by: isize) -> bool {
        self.next(by).is_some()
    }

    /// Heads for the place `by` places on, or back when it is negative, returning it.
    pub fn go(&mut self, by: isize) -> Option<Place> {
        let next = self.next(by)?;
        self.heading = Some(next);
        self.places.get(next).cloned()
    }

    fn next(&self, by: isize) -> Option<usize> {
        // Going on while a file is still being read, or after it couldn't be, passes it.
        let from = self.heading.unwrap_or(self.current);
        let here = self.places.get(from)?;
        // The cursor left it as the last document closed, so it is what comes before nothing.
        if by < 0 && self.heading.is_none() && matches!(here.file, File::Closed(_)) {
            return Some(from);
        }
        let mut next = from;
        loop {
            next = next.checked_add_signed(by)?;
            // Closing a document between two places can leave the same one twice.
            if self.places.get(next)? != here {
                return Some(next);
            }
        }
    }
}

/// Where a byte of `before` is in `after`, taking all between their common start and end for one
/// edit.
fn shift(before: &str, after: &str) -> impl Fn(u32) -> u32 + use<> {
    let common = |a: &mut dyn Iterator<Item = u8>, b: &mut dyn Iterator<Item = u8>| {
        a.zip(b).take_while(|(a, b)| a == b).count()
    };
    let start = common(&mut before.bytes(), &mut after.bytes());
    let end = common(
        &mut before.bytes().skip(start).rev(),
        &mut after.bytes().skip(start).rev(),
    );
    let old = (before.len() - end) as u32;
    let new = (after.len() - end) as u32;
    let start = start as u32;

    move |offset| {
        if offset < start {
            offset
        } else if offset >= old {
            offset - old + new
        } else {
            offset.min(new)
        }
    }
}

#[cfg(test)]
mod tests {
    use matcha_core::{Document, EditOp};

    use super::*;

    /// Open documents of 100 numbered lines each, seven bytes long, and the history of their
    /// cursors.
    struct Editors {
        history: State,
        open: BTreeMap<Id, (Option<Path>, Document)>,
    }

    const A: u64 = 1;
    const B: u64 = 2;

    fn line(number: u32) -> u32 {
        number * 7
    }

    impl Editors {
        fn new() -> Self {
            let text: String = (0..100).map(|line| format!("line{line:02}\n")).collect();
            let open = [(A, Some("a.wesl")), (B, None)].map(|(id, path)| {
                let path = path.map(|path| Path::new(path).unwrap());
                (Id::numbered(id), (path, Document::new(&text).unwrap()))
            });
            Self {
                history: State::default(),
                open: open.into(),
            }
        }

        fn observe(&mut self, id: u64, offset: u32, jumped: bool) {
            let open = &self.open;
            self.history.follow(|id| {
                let (path, document) = open.get(&id)?;
                Some((path.as_ref(), document.snapshot()))
            });
            let id = Id::numbered(id);
            let (path, document) = &open[&id];
            self.history
                .observe(id, path.as_ref(), document.snapshot(), offset, jumped);
        }

        /// Closes the document `id` with no other one open.
        fn close_last(&mut self, id: u64) -> (Option<Path>, Document) {
            let closed = self.open.remove(&Id::numbered(id)).unwrap();
            self.history.follow(|_| None);
            closed
        }

        fn at(&mut self, id: u64, number: u32) {
            self.observe(id, line(number), false);
        }

        /// Goes `by` places and gets there, returning the document and the byte.
        fn go(&mut self, by: isize) -> Option<(u64, u32)> {
            let place = self.history.go(by)?;
            let id = [A, B]
                .into_iter()
                .find(|id| place.file == File::Open(Id::numbered(*id)))
                .expect("the file is open");
            self.observe(id, place.offset, false);
            Some((id, place.offset))
        }

        fn insert(&mut self, id: u64, at: u32, text: &str) {
            let (_, document) = self.open.get_mut(&Id::numbered(id)).unwrap();
            document.edit(vec![EditOp::new(at..at, text)]).unwrap();
        }
    }

    #[test]
    fn only_moves_of_ten_lines_are_jumps() {
        let mut editors = Editors::new();
        editors.at(A, 0);
        editors.at(A, 9);
        editors.at(A, 18);
        assert!(!editors.history.leads(-1), "small moves add up to none");

        editors.at(A, 28);
        assert_eq!(editors.go(-1), Some((A, line(18))));
        assert_eq!(editors.go(-1), None);
        assert_eq!(editors.go(1), Some((A, line(28))));
        assert_eq!(editors.go(1), None);
    }

    #[test]
    fn another_document_and_a_definition_are_always_jumps() {
        let mut editors = Editors::new();
        editors.at(A, 3);
        editors.at(B, 3);
        editors.observe(B, line(4), true);

        assert_eq!(editors.go(-1), Some((B, line(3))));
        assert_eq!(editors.go(-1), Some((A, line(3))));
    }

    #[test]
    fn a_jump_after_going_back_drops_the_places_ahead() {
        let mut editors = Editors::new();
        for number in [0, 20, 40] {
            editors.at(A, number);
        }
        editors.go(-1);
        editors.go(-1);
        editors.at(A, 60);

        assert!(!editors.history.leads(1));
        assert_eq!(editors.go(-1), Some((A, line(0))));
    }

    #[test]
    fn the_oldest_places_are_forgotten() {
        let mut editors = Editors::new();
        for jump in 0..60 {
            editors.at(A, if jump % 2 == 0 { 0 } else { 50 });
        }

        let back = std::iter::from_fn(|| editors.go(-1)).count();
        assert_eq!(back, LIMIT - 1);
    }

    #[test]
    fn places_move_with_edits() {
        let mut editors = Editors::new();
        editors.at(A, 5);
        editors.at(A, 50);
        editors.at(B, 0);
        editors.insert(A, line(20), "ä new line\n");
        editors.at(B, 0);

        assert_eq!(editors.go(-1), Some((A, line(50) + 12)));
        assert_eq!(editors.go(-1), Some((A, line(5))));
        let (_, document) = editors.open.get_mut(&Id::numbered(A)).unwrap();
        assert!(document.undo());
        editors.at(A, 5);
        assert_eq!(editors.go(1), Some((A, line(50))));
    }

    #[test]
    fn pasting_many_lines_is_no_jump() {
        let mut editors = Editors::new();
        editors.at(A, 5);
        let text = "pasted\n".repeat(30);
        editors.insert(A, line(5), &text);
        editors.at(A, 35);

        assert!(!editors.history.leads(-1));
    }

    #[test]
    fn a_place_in_deleted_text_ends_up_where_it_was() {
        let shift = shift("one two three", "one three");
        assert_eq!([0, 5, 8, 13].map(shift), [0, 5, 5, 9]);
    }

    #[test]
    fn a_closed_file_is_opened_again_by_its_path() {
        let mut editors = Editors::new();
        editors.at(A, 5);
        editors.at(B, 0);
        let (path, document) = editors.open.remove(&Id::numbered(A)).unwrap();
        editors.at(B, 0);

        let place = editors.history.go(-1).unwrap();
        assert_eq!(place.file, File::Closed(path.clone().unwrap()));
        editors.at(B, 1);
        assert!(!editors.history.leads(-1), "still on the way there");

        // It gets another number as it opens again.
        editors.open.insert(Id::numbered(3), (path, document));
        editors.at(3, 5);
        assert_eq!(editors.go(1), Some((B, line(1))));
    }

    #[test]
    fn going_back_opens_the_last_file_that_closed() {
        let mut editors = Editors::new();
        editors.at(A, 0);
        editors.at(A, 50);
        let closed = editors.close_last(A);

        let place = editors.history.go(-1).unwrap();
        assert_eq!(place.offset, line(50));
        editors.open.insert(Id::numbered(A), closed);
        editors.at(A, 50);
        assert_eq!(editors.go(-1), Some((A, line(0))));
    }

    #[test]
    fn places_in_a_closed_document_without_a_path_go() {
        let mut editors = Editors::new();
        editors.at(A, 5);
        editors.at(B, 0);
        editors.at(A, 5);
        editors.at(A, 50);
        editors.go(-1);
        editors.open.remove(&Id::numbered(B));
        editors.at(A, 5);

        assert_eq!(editors.go(1), Some((A, line(50))));
        assert_eq!(editors.go(-1), Some((A, line(5))));
        assert_eq!(editors.go(-1), None, "the same place twice is one");
    }
}
