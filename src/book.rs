use std::collections::BTreeMap;

use crate::model::SubKey;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seq {
    InOrder,
    Gap,
    Stale,
    Syncing,
}

#[derive(Clone, Debug, Default)]
pub struct Sequencer {
    last: BTreeMap<SubKey, Option<u64>>,
}

impl Sequencer {
    pub fn snapshot(&mut self, key: SubKey, seq: u64) {
        self.last.insert(key, Some(seq));
    }

    pub fn delta(&mut self, key: SubKey, prev: u64, seq: u64) -> Seq {
        let Some(slot) = self.last.get_mut(&key) else {
            return Seq::Syncing;
        };
        match *slot {
            None => Seq::Syncing,
            Some(last) if seq <= last => Seq::Stale,
            Some(last) if prev == last => {
                *slot = Some(seq);
                Seq::InOrder
            }
            Some(_) => {
                *slot = None;
                Seq::Gap
            }
        }
    }

    pub fn reset(&mut self, key: SubKey) {
        self.last.insert(key, None);
    }

    pub fn remove(&mut self, key: &SubKey) {
        self.last.remove(key);
    }

    pub fn clear(&mut self) {
        self.last.clear();
    }
}
