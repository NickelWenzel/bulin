//! The queue that changes a folder's storage, one op at a time and in order.

use std::collections::VecDeque;

use super::Handle;
use crate::core::folder::{Change, Expect, Path, same_text};

/// One file to write, carrying its folder so it can never land in another.
#[derive(Debug, Clone)]
pub struct Write {
    pub handle: Handle,
    pub path: Path,
    pub text: String,
    pub expect: Expect,
}

/// One change to the folder's storage, run in order with the others, carrying its folder.
#[derive(Debug, Clone)]
pub enum Op {
    Write(Write),
    CreateDir {
        handle: Handle,
        path: Path,
    },
    Rename {
        handle: Handle,
        from: Path,
        to: Path,
    },
    Remove {
        handle: Handle,
        path: Path,
    },
}

/// The folder's ops, in order, one at a time: the head is in flight until its completion arrives,
/// so later ops can expect what it leaves on disk.
#[derive(Debug, Default)]
pub struct Queue {
    ops: VecDeque<Op>,
}

impl Op {
    /// Whether this op writes or creates `path`, or moves or removes it or a directory holding it.
    fn touches(&self, path: &Path) -> bool {
        match self {
            Op::Write(write) => write.path == *path,
            Op::CreateDir { path: created, .. } => created == path,
            Op::Rename { .. } | Op::Remove { .. } => self.displaces(path),
        }
    }

    /// Whether this op moves `path` away or onto it, or removes it, itself or through a directory
    /// holding it.
    fn displaces(&self, path: &Path) -> bool {
        match self {
            Op::Rename { from, to, .. } => within(path, from) || within(path, to),
            Op::Remove { path: removed, .. } => within(path, removed),
            Op::Write(_) | Op::CreateDir { .. } => false,
        }
    }
}

impl Queue {
    /// Queues `op`, returning the op to start now, if any. A write replaces a queued write to the
    /// same path that hasn't started, keeping its expectation, which is what the ops before it
    /// leave on disk, unless a rename or removal of the path comes between them: the write then
    /// queues after it, so the rename doesn't carry text saved after it was asked for.
    pub fn push(&mut self, op: Op) -> Option<Op> {
        if let Op::Write(write) = &op {
            let queued = self
                .ops
                .iter_mut()
                .skip(1)
                .rev()
                .take_while(|queued| !queued.displaces(&write.path))
                .find_map(|queued| match queued {
                    Op::Write(queued) if queued.path == write.path => Some(queued),
                    Op::Write(_) | Op::CreateDir { .. } | Op::Rename { .. } | Op::Remove { .. } => {
                        None
                    }
                });
            if let Some(queued) = queued {
                queued.text.clone_from(&write.text);
                return None;
            }
        }
        self.ops.push_back(op);
        (self.ops.len() == 1).then(|| self.ops[0].clone())
    }

    /// Queues the user's save of `path`, returning the op to start now, if any. It expects the
    /// newest queued text for the path, or else `base`, the text last loaded or saved, with `None`
    /// meaning no file.
    pub fn save(
        &mut self,
        handle: Handle,
        path: Path,
        text: String,
        base: Option<String>,
    ) -> Option<Op> {
        let expect = match self.newest(&path) {
            Some(newest) => Expect::Text(newest.to_owned()),
            None => base.map_or(Expect::Missing, Expect::Text),
        };
        self.push(Op::Write(Write {
            handle,
            path,
            text,
            expect,
        }))
    }

    /// Finishes the op in flight, returning the next one to start. A failed write takes the queued
    /// writes to its path with it, since they expect what it would have written; a failed creation,
    /// rename or removal takes nothing.
    pub fn complete(&mut self, ok: bool) -> Option<Op> {
        if let Some(Op::Write(done)) = self.ops.pop_front()
            && !ok
        {
            self.ops
                .retain(|op| !matches!(op, Op::Write(write) if write.path == done.path));
        }
        self.ops.front().cloned()
    }

    /// The newest text queued or in flight for `path`, unless a later op moves, removes or creates
    /// it, after which only storage knows.
    pub fn newest(&self, path: &Path) -> Option<&str> {
        match self.ops.iter().rev().find(|op| op.touches(path))? {
            Op::Write(write) => Some(&write.text),
            Op::CreateDir { .. } | Op::Rename { .. } | Op::Remove { .. } => None,
        }
    }

    /// Whether storage reporting `change` is bulin's own doing: a file changed to the text of a
    /// queued or in-flight write, or a path the op in flight moves away, onto or removes. An op
    /// still queued hasn't touched storage, so what changes there is someone else's.
    pub fn is_echo(&self, change: &Change) -> bool {
        let in_flight = self.ops.front();
        match change {
            Change::Changed { path, text } => {
                let written = text.as_deref().is_some_and(|text| {
                    self.ops.iter().any(|op| {
                        matches!(op, Op::Write(write) if write.path == *path && same_text(&write.text, text))
                    })
                });
                written || matches!(in_flight, Some(Op::Rename { to, .. }) if within(path, to))
            }
            Change::Removed(path) => matches!(
                in_flight,
                Some(Op::Rename { from: gone, .. } | Op::Remove { path: gone, .. }) if within(path, gone)
            ),
        }
    }

    /// Whether no op is queued or in flight.
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// The ops in order, the one in flight first.
    #[cfg(test)]
    pub(super) fn ops(&self) -> &VecDeque<Op> {
        &self.ops
    }
}

/// Whether `path` is `dir` or lies in it.
pub(super) fn within(path: &Path, dir: &Path) -> bool {
    path == dir || path.strip_prefix(dir).is_some()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn path(text: &str) -> Path {
        Path::new(text).unwrap()
    }

    fn handle() -> Handle {
        Handle::new(PathBuf::from("/folder"))
    }

    fn write(file: &str, text: &str) -> Op {
        Op::Write(Write {
            handle: handle(),
            path: path(file),
            text: text.to_owned(),
            expect: Expect::Anything,
        })
    }

    fn rename(from: &str, to: &str) -> Op {
        Op::Rename {
            handle: handle(),
            from: path(from),
            to: path(to),
        }
    }

    fn remove(file: &str) -> Op {
        Op::Remove {
            handle: handle(),
            path: path(file),
        }
    }

    /// The write `op` is.
    fn written(op: Option<Op>) -> Write {
        match op {
            Some(Op::Write(write)) => write,
            other => panic!("not a write: {other:?}"),
        }
    }

    fn changed(file: &str, text: Option<&str>) -> Change {
        Change::Changed {
            path: path(file),
            text: text.map(str::to_owned),
        }
    }

    #[test]
    fn two_quick_saves_dont_conflict() {
        let mut queue = Queue::default();
        let a = written(queue.save(handle(), path("main.wesl"), "a".into(), Some("base".into())));
        assert_eq!(a.expect, Expect::Text("base".into()));

        assert!(
            queue
                .save(handle(), path("main.wesl"), "b".into(), Some("base".into()))
                .is_none()
        );
        let b = written(queue.complete(true));
        assert_eq!(b.text, "b");
        assert_eq!(b.expect, Expect::Text("a".into()));
    }

    #[test]
    fn a_coalesced_save_keeps_the_replaced_expectation() {
        let mut queue = Queue::default();
        let _ = queue.save(handle(), path("main.wesl"), "a".into(), None);
        let _ = queue.save(handle(), path("main.wesl"), "b".into(), None);
        let _ = queue.save(handle(), path("main.wesl"), "c".into(), None);

        let next = written(queue.complete(true));
        assert_eq!(next.text, "c");
        assert_eq!(next.expect, Expect::Text("a".into()));
        assert!(queue.complete(true).is_none());
    }

    #[test]
    fn an_echo_after_more_typing_is_recognized() {
        let mut queue = Queue::default();
        let _ = queue.save(handle(), path("main.wesl"), "a\nb".into(), None);

        assert!(queue.is_echo(&changed("main.wesl", Some("a\r\nb"))));
        assert!(!queue.is_echo(&changed("main.wesl", Some("a\nbc"))));
        assert!(!queue.is_echo(&changed("other.wesl", Some("a\nb"))));
    }

    #[test]
    fn a_failed_write_drops_later_writes_to_the_same_path() {
        let mut queue = Queue::default();
        let _ = queue.push(write("main.wesl", "a"));
        let _ = queue.push(write("other.wesl", "x"));
        let _ = queue.push(write("main.wesl", "b"));

        let next = written(queue.complete(false));
        assert_eq!(next.path, path("other.wesl"));
        assert_eq!(queue.newest(&path("main.wesl")), None);
        assert!(queue.complete(true).is_none());
        assert!(queue.is_empty());
    }

    #[test]
    fn writes_start_in_order() {
        let mut queue = Queue::default();
        let first = written(queue.push(write("b.wesl", "1")));
        assert_eq!(first.path, path("b.wesl"));
        assert!(queue.push(write("a.wesl", "2")).is_none());
        assert!(queue.push(write("c.wesl", "3")).is_none());

        let order = std::iter::from_fn(|| queue.complete(true))
            .map(|op| written(Some(op)).path.as_str().to_owned())
            .collect::<Vec<_>>();
        assert_eq!(order, ["a.wesl", "c.wesl"]);
    }

    #[test]
    fn a_rename_doesnt_overtake_a_queued_write() {
        let mut queue = Queue::default();
        let first = written(queue.push(write("a.wesl", "a")));
        assert_eq!(first.path, path("a.wesl"));

        assert!(queue.push(rename("a.wesl", "b.wesl")).is_none());
        assert!(matches!(
            queue.complete(true),
            Some(Op::Rename { from, .. }) if from == path("a.wesl")
        ));
    }

    #[test]
    fn a_write_isnt_coalesced_across_a_rename() {
        let mut queue = Queue::default();
        let _ = queue.push(write("x.wesl", "x"));
        let _ = queue.push(write("a.wesl", "A"));
        let _ = queue.push(rename("a.wesl", "b.wesl"));
        assert!(queue.push(write("a.wesl", "A'")).is_none());

        assert_eq!(written(queue.complete(true)).text, "A");
        assert!(matches!(queue.complete(true), Some(Op::Rename { .. })));
        assert_eq!(written(queue.complete(true)).text, "A'");
        assert!(queue.complete(true).is_none());
    }

    #[test]
    fn newest_is_none_after_a_queued_rename_or_remove() {
        let mut queue = Queue::default();
        let _ = queue.push(write("a.wesl", "a"));
        let _ = queue.push(write("dir/c.wesl", "c"));
        assert_eq!(queue.newest(&path("a.wesl")), Some("a"));

        let _ = queue.push(rename("a.wesl", "b.wesl"));
        assert_eq!(queue.newest(&path("a.wesl")), None);
        assert_eq!(queue.newest(&path("b.wesl")), None);

        let _ = queue.push(remove("dir"));
        assert_eq!(queue.newest(&path("dir/c.wesl")), None);

        let _ = queue.push(write("a.wesl", "again"));
        assert_eq!(queue.newest(&path("a.wesl")), Some("again"));
        let base = Some("base".to_owned());
        let save = queue.save(handle(), path("b.wesl"), "b".into(), base);
        assert!(save.is_none());
        let saved = queue.ops.back().cloned();
        assert_eq!(written(saved).expect, Expect::Text("base".to_owned()));
    }

    #[test]
    fn removals_under_an_in_flight_rename_are_echoes() {
        let mut queue = Queue::default();
        let _ = queue.push(write("x.wesl", "x"));
        let _ = queue.push(rename("dir", "moved"));
        let removed = Change::Removed(path("dir/a.wesl"));
        assert!(!queue.is_echo(&removed), "a queued rename hasn't run");

        assert!(queue.complete(true).is_some());
        assert!(queue.is_echo(&removed));
        assert!(queue.is_echo(&Change::Removed(path("dir"))));
        assert!(queue.is_echo(&changed("moved/a.wesl", Some("a"))));
        assert!(queue.is_echo(&changed("moved/notes.md", None)));
        assert!(!queue.is_echo(&Change::Removed(path("other.wesl"))));
        assert!(!queue.is_echo(&changed("dir/a.wesl", Some("a"))));

        let _ = queue.complete(true);
        let _ = queue.push(remove("gone"));
        assert!(queue.is_echo(&Change::Removed(path("gone/a.wesl"))));
        assert!(!queue.is_echo(&changed("gone/a.wesl", Some("a"))));
    }

    #[test]
    fn a_failed_rename_drops_nothing() {
        let mut queue = Queue::default();
        let _ = queue.push(rename("a.wesl", "b.wesl"));
        let _ = queue.push(write("a.wesl", "a"));
        let _ = queue.push(write("b.wesl", "b"));

        assert_eq!(written(queue.complete(false)).path, path("a.wesl"));
        assert_eq!(written(queue.complete(true)).path, path("b.wesl"));
    }

    #[test]
    fn the_queue_isnt_empty_while_a_remove_is_in_flight() {
        let mut queue = Queue::default();
        assert!(matches!(
            queue.push(remove("a.wesl")),
            Some(Op::Remove { .. })
        ));
        assert!(!queue.is_empty());
        assert!(queue.complete(true).is_none());
        assert!(queue.is_empty());
    }
}
