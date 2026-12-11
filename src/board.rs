//! Slot → clip bindings. Serialized as a readable map, e.g. `Q = "a1b2c3"`.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::input::keys::{SLOT_COUNT, Slot};
use crate::library::ClipId;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Board {
    slots: [Option<ClipId>; SLOT_COUNT],
}

impl Default for Board {
    fn default() -> Self {
        Self { slots: std::array::from_fn(|_| None) }
    }
}

impl Board {
    pub fn get(&self, slot: Slot) -> Option<&ClipId> {
        self.slots[slot.index()].as_ref()
    }

    pub fn set(&mut self, slot: Slot, clip: Option<ClipId>) {
        self.slots[slot.index()] = clip;
    }

    /// Unbind a clip from every slot (e.g. when it is deleted).
    pub fn unbind_clip(&mut self, id: &str) {
        for s in &mut self.slots {
            if s.as_deref() == Some(id) {
                *s = None;
            }
        }
    }

    pub fn slots_for(&self, id: &str) -> Vec<Slot> {
        Slot::all().filter(|&s| self.get(s).map(String::as_str) == Some(id)).collect()
    }

    pub fn bound_mask(&self) -> [bool; SLOT_COUNT] {
        std::array::from_fn(|i| self.slots[i].is_some())
    }

    pub fn iter(&self) -> impl Iterator<Item = (Slot, &ClipId)> {
        Slot::all().filter_map(|s| self.get(s).map(|id| (s, id)))
    }

    /// First free slot in board order, if any.
    pub fn first_free(&self) -> Option<Slot> {
        Slot::all().find(|&s| self.get(s).is_none())
    }
}

impl Serialize for Board {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let map: BTreeMap<String, &ClipId> = self.iter().map(|(s, id)| (s.name(), id)).collect();
        map.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Board {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let map = BTreeMap::<String, ClipId>::deserialize(deserializer)?;
        let mut board = Board::default();
        for (name, id) in map {
            if let Some(slot) = Slot::from_name(&name) {
                board.set(slot, Some(id));
            }
        }
        Ok(board)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(name: &str) -> Slot {
        Slot::from_name(name).unwrap()
    }

    #[test]
    fn bind_unbind_and_mask() {
        let mut b = Board::default();
        assert_eq!(b.first_free(), Some(Slot(0)));
        b.set(slot("1"), Some("a".into()));
        b.set(slot("Q"), Some("a".into()));
        b.set(slot("/"), Some("b".into()));
        assert_eq!(b.slots_for("a"), vec![slot("1"), slot("Q")]);
        assert_eq!(b.first_free(), Some(slot("`")));
        let mask = b.bound_mask();
        assert!(mask[slot("1").index()] && mask[slot("Q").index()] && mask[slot("/").index()]);
        assert!(!mask[slot("2").index()]);
        b.unbind_clip("a");
        assert_eq!(b.slots_for("a"), vec![]);
        assert_eq!(b.get(slot("/")).map(String::as_str), Some("b"));
    }

    #[test]
    fn serializes_as_named_map() {
        let mut b = Board::default();
        b.set(Slot::from_name("q").unwrap(), Some("clip1".into()));
        b.set(Slot::from_name("1").unwrap(), Some("clip2".into()));
        let json = serde_json::to_string(&b).unwrap();
        assert_eq!(json, r#"{"1":"clip2","Q":"clip1"}"#);
        let back: Board = serde_json::from_str(&json).unwrap();
        assert_eq!(back, b);
        // Unknown slot names are ignored rather than failing the whole file.
        let lenient: Board = serde_json::from_str(r#"{"Q":"x","F13":"y"}"#).unwrap();
        assert_eq!(lenient.iter().count(), 1);
    }

    #[test]
    fn punctuation_keys_round_trip_through_toml() {
        let mut b = Board::default();
        for (name, id) in [("`", "a"), ("\\", "b"), ("'", "c"), ("[", "d"), ("=", "e"), ("/", "f")] {
            b.set(slot(name), Some(id.into()));
        }
        #[derive(Serialize, Deserialize, PartialEq, Debug)]
        struct Wrap {
            board: Board,
        }
        let text = toml::to_string(&Wrap { board: b.clone() }).unwrap();
        let back: Wrap = toml::from_str(&text).unwrap();
        assert_eq!(back.board, b, "{text}");
    }
}
