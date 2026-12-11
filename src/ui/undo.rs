//! One level of undo for destructive edits: unbinding, moving and swapping
//! keys, deleting clips, and tag changes. Every such edit happens at once and
//! offers Undo (toast button or Ctrl+Z) instead of asking first.

use crate::board::Board;
use crate::input::keys::Slot;
use crate::library::{Clip, ClipId, TagId};

/// How to put things back.
#[derive(Clone, Debug, PartialEq)]
pub enum UndoAction {
    /// Restore every key binding.
    Bindings(Box<Board>),
    /// Bring back a deleted clip: its library entry, its file (moved to the
    /// trash folder) and the keys it was on.
    Clips(Vec<DeletedClip>),
    /// Restore a clip's tags.
    Tags { clip: ClipId, tags: Vec<TagId> },
}

#[derive(Clone, Debug, PartialEq)]
pub struct DeletedClip {
    pub clip: Clip,
    /// Library position it was at.
    pub index: usize,
    pub slots: Vec<Slot>,
}

/// The last undoable edit.
#[derive(Default)]
pub struct Undo {
    last: Option<(String, UndoAction)>,
}

impl Undo {
    /// Remember how to undo `what` (a past-tense description: "Unbound Q").
    pub fn push(&mut self, what: impl Into<String>, action: UndoAction) {
        self.last = Some((what.into(), action));
    }

    pub fn take(&mut self) -> Option<(String, UndoAction)> {
        self.last.take()
    }

    pub fn peek(&self) -> Option<&str> {
        self.last.as_ref().map(|(w, _)| w.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_the_last_edit() {
        let mut u = Undo::default();
        assert!(u.take().is_none());
        u.push("Unbound Q", UndoAction::Bindings(Box::default()));
        u.push("Unbound W", UndoAction::Tags { clip: "c".into(), tags: vec![1] });
        assert_eq!(u.peek(), Some("Unbound W"));
        let (what, action) = u.take().unwrap();
        assert_eq!(what, "Unbound W");
        assert!(matches!(action, UndoAction::Tags { .. }));
        assert!(u.take().is_none(), "undo is one level");
    }
}
