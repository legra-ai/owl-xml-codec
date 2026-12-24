//! A bounded table of IRIs a document has already produced.

use std::hash::Hasher;

use iri_rfc3987::Iri;
use rustc_hash::FxHasher;

use crate::{Error, text_budget::TextBudget};

/// A key and its IRI.
type Entry = (Box<str>, Iri<String>);

/// The hash of a place without an entry.
const FREE: u16 = 0;

/// IRIs keyed by their source text.
///
/// A hit clones the stored IRI instead of validating and resolving the text
/// again. The table empties itself when it reaches a cap, so a document with
/// many distinct IRIs keeps a constant footprint.
///
/// A key is looked for in at most [`Self::MAX_PROBE`] places, starting at
/// one that its hash selects. The hash has no secret, so a document can
/// choose keys that share their places: a key without a free place is not
/// remembered, and costs what a new key costs each time.
#[derive(Default)]
pub(super) struct InternTable {
    /// The hash of the entry at each place, or [`FREE`].
    // bounded: at most `2 * MAX_ENTRIES` places, a power of two.
    hashes: Vec<u16>,
    // bounded: as `hashes`, with `MAX_TEXT` bytes of key and IRI text, and
    // the caller's limit on `Self::bytes`.
    entries: Vec<Option<Entry>>,
    count: usize,
    /// The key and IRI text of all entries.
    text: usize,
}

impl InternTable {
    const MAX_ENTRIES: usize = 4096;
    const MAX_TEXT: usize = 256 * 1024;
    /// The most places a key is looked for in. In a table at most half full,
    /// keys that were not chosen to collide practically always find a free
    /// place within them.
    const MAX_PROBE: usize = 16;
    /// The fewest places a table with entries has.
    const MIN_PLACES: usize = 4;
    /// The bytes of one place, with its hash.
    const PLACE: usize = size_of::<Option<Entry>>() + size_of::<u16>();
    /// The most a table takes: it doubles its places when three quarters are
    /// taken, and holds the old ones meanwhile.
    pub(super) const MAX_BYTES: usize = Self::MAX_TEXT + 3 * Self::MAX_ENTRIES * Self::PLACE;

    fn hash(key: &str) -> u16 {
        let mut hasher = FxHasher::default();
        hasher.write(key.as_bytes());
        // The low bits, which select the place, depend on every byte.
        #[expect(clippy::cast_possible_truncation, reason = "a part of the hash")]
        let hash = hasher.finish() as u16;
        hash.max(FREE + 1)
    }

    /// The places for `hash`, in the order they are filled. A table with
    /// fewer than `MAX_PROBE` places has a free one, where a search ends.
    fn probe(&self, hash: u16) -> impl Iterator<Item = usize> + use<> {
        let mask = self.hashes.len().wrapping_sub(1);
        let steps = if self.hashes.is_empty() {
            0
        } else {
            Self::MAX_PROBE
        };
        (0..steps).map(move |step| (usize::from(hash) + step) & mask)
    }

    /// The IRI of the key with `hash` that `is` the wanted one.
    fn find(&self, hash: u16, mut is: impl FnMut(&str) -> bool) -> Option<&Iri<String>> {
        for place in self.probe(hash) {
            let found = self.hashes[place];
            if found == FREE {
                return None;
            }
            if found == hash
                && let Some((key, iri)) = &self.entries[place]
                && is(key)
            {
                return Some(iri);
            }
        }
        None
    }

    /// The IRI for `key`, made and remembered when it is new and the table
    /// can hold it in `limit` bytes together with `other`. Whichever table
    /// fills first has the room until it starts again. `budget` is charged
    /// for the IRI either way.
    pub(super) fn get_or_try_insert(
        &mut self,
        key: &str,
        other: &Self,
        limit: usize,
        budget: &mut TextBudget,
        make: impl FnOnce() -> Result<Iri<String>, Error>,
    ) -> Result<Iri<String>, Error> {
        let hash = Self::hash(key);
        if let Some(iri) = self.find(hash, |known| known == key) {
            budget.charge(iri.as_str().len())?;
            return Ok(iri.clone());
        }
        let iri = make()?;
        budget.charge(iri.as_str().len())?;
        self.remember(hash, key, &iri, limit - other.bytes());
        Ok(iri)
    }

    /// Remember an IRI, unless it does not fit or its places are taken.
    fn remember(&mut self, hash: u16, key: &str, iri: &Iri<String>, limit: usize) {
        let text = key.len() + iri.as_str().len();
        if !self.has_room(text, limit) && !self.make_room(text, limit) {
            return;
        }
        let mut place = self.free(hash);
        if place.is_none() && self.count > self.hashes.len() / 2 && self.may_grow(text, limit) {
            self.grow();
            place = self.free(hash);
        }
        if let Some(place) = place {
            self.fill(place, hash, (key.into(), iri.clone()));
        }
    }

    /// The first free place for `hash`.
    fn free(&self, hash: u16) -> Option<usize> {
        self.probe(hash).find(|&place| self.hashes[place] == FREE)
    }

    fn fill(&mut self, place: usize, hash: u16, entry: Entry) {
        self.count += 1;
        self.text += Self::text(&entry);
        self.hashes[place] = hash;
        self.entries[place] = Some(entry);
    }

    fn text((key, iri): &Entry) -> usize {
        key.len() + iri.as_str().len()
    }

    /// How many entries the table takes before it grows.
    fn capacity(&self) -> usize {
        self.hashes.len() / 4 * 3
    }

    /// Whether an entry with `text` bytes fits as the table is.
    fn has_room(&self, text: usize, limit: usize) -> bool {
        self.count < self.capacity()
            && self.count < Self::MAX_ENTRIES
            && self.text + text <= Self::MAX_TEXT
            && self.bytes() + text <= limit
    }

    /// Whether the table and one twice its size fit beside `text` bytes.
    fn may_grow(&self, text: usize, limit: usize) -> bool {
        let growth = self.grown() * Self::PLACE;
        self.count < Self::MAX_ENTRIES
            && self.text + text <= Self::MAX_TEXT
            && self.bytes() + growth + text <= limit
    }

    /// The places the table has after it grows.
    fn grown(&self) -> usize {
        (2 * self.hashes.len()).max(Self::MIN_PLACES)
    }

    fn grow(&mut self) {
        self.rebuild(self.grown(), |_| true);
    }

    /// Grow, or forget the others. Whether an entry with `text` bytes fits
    /// then.
    #[cold]
    fn make_room(&mut self, text: usize, limit: usize) -> bool {
        if self.count == self.capacity() && self.may_grow(text, limit) {
            self.grow();
        } else {
            self.clear();
        }
        if self.has_room(text, limit) {
            return true;
        }
        *self = Self::default();
        if text > Self::MAX_TEXT || !self.may_grow(text, limit) {
            return false;
        }
        self.grow();
        true
    }

    /// Put the entries whose key `keep` accepts in a table of `places`.
    fn rebuild(&mut self, places: usize, keep: impl Fn(&str) -> bool) {
        let mut entries = Vec::new();
        entries.resize_with(places, || None);
        let old = std::mem::replace(
            self,
            Self {
                hashes: vec![FREE; places],
                entries,
                ..Self::default()
            },
        );
        for (hash, entry) in old.hashes.into_iter().zip(old.entries) {
            if let Some(entry) = entry.filter(|(key, _)| keep(key))
                && let Some(place) = self.free(hash)
            {
                self.fill(place, hash, entry);
            }
        }
    }

    /// The bytes the table takes.
    pub(super) fn bytes(&self) -> usize {
        self.text + self.hashes.len() * Self::PLACE
    }

    /// Whether nothing is remembered.
    pub(super) fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Forget the entries whose key `keep` refuses.
    pub(super) fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        // A search ends at a free place, so entries are not just taken out.
        self.rebuild(self.hashes.len(), keep);
    }

    /// Keep what an earlier document left only when it fits in `limit`.
    pub(super) fn fit(&mut self, limit: usize) {
        if self.bytes() > limit {
            *self = Self::default();
        }
    }

    pub(super) fn clear(&mut self) {
        self.hashes.fill(FREE);
        self.entries.fill_with(|| None);
        self.count = 0;
        self.text = 0;
    }
}

#[cfg(test)]
mod tests;
