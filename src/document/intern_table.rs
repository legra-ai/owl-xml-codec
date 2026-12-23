//! A bounded table of IRIs a document has already produced.

use iri_rfc3987::Iri;
use rustc_hash::FxHashMap;

use crate::{Error, text_budget::TextBudget};

/// IRIs keyed by their source text.
///
/// A hit clones the stored IRI instead of validating and resolving the text
/// again. The table empties itself when it reaches a cap, so a document with
/// many distinct IRIs keeps a constant footprint.
#[derive(Default)]
pub(super) struct InternTable {
    // bounded: at most `MAX_ENTRIES` entries, `MAX_TEXT` bytes of key and IRI
    // text, and the caller's limit on `Self::bytes`.
    entries: FxHashMap<Box<str>, Iri<String>>,
    /// The key and IRI text of all entries.
    text: usize,
    /// The bytes of the hash table itself.
    places: usize,
}

impl InternTable {
    const MAX_ENTRIES: usize = 4096;
    const MAX_TEXT: usize = 256 * 1024;
    /// One place in the hash table, with its control byte.
    const PLACE: usize = size_of::<(Box<str>, Iri<String>)>() + 1;
    /// The most a table takes: it doubles its places when seven eighths are
    /// taken, and holds the old ones meanwhile.
    pub(super) const MAX_BYTES: usize = Self::MAX_TEXT + 3 * Self::MAX_ENTRIES * Self::PLACE;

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
        if let Some(iri) = self.entries.get(key) {
            budget.charge(iri.as_str().len())?;
            return Ok(iri.clone());
        }
        let iri = make()?;
        budget.charge(iri.as_str().len())?;
        let text = key.len() + iri.as_str().len();
        if self.has_room(text, limit - other.bytes()) {
            self.entries.insert(key.into(), iri.clone());
            self.text += text;
        } else {
            self.insert_making_room(key, &iri, limit - other.bytes());
        }
        Ok(iri)
    }

    /// Whether an entry with `text` bytes fits as the table is.
    fn has_room(&self, text: usize, limit: usize) -> bool {
        let count = self.entries.len();
        count < self.entries.capacity()
            && count < Self::MAX_ENTRIES
            && self.text + text <= Self::MAX_TEXT
            && self.bytes() + text <= limit
    }

    /// Remember an IRI after the table has grown or forgotten the others,
    /// unless it does not fit even then.
    #[cold]
    fn insert_making_room(&mut self, key: &str, iri: &Iri<String>, limit: usize) {
        let text = key.len() + iri.as_str().len();
        let growth = 2 * self.places.max(2 * Self::PLACE);
        if self.entries.len() == self.entries.capacity()
            && self.text + text <= Self::MAX_TEXT
            && self.bytes() + growth + text <= limit
        {
            self.entries.reserve(1);
            self.places = growth;
        } else {
            self.clear();
        }
        if !self.has_room(text, limit) {
            *self = Self::default();
            let places = 4 * Self::PLACE;
            if text > Self::MAX_TEXT || places + text > limit {
                return;
            }
            self.entries.reserve(1);
            self.places = places;
        }
        self.entries.insert(key.into(), iri.clone());
        self.text += text;
    }

    /// The bytes the table takes.
    pub(super) fn bytes(&self) -> usize {
        self.text + self.places
    }

    /// Whether nothing is remembered.
    pub(super) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Forget the entries whose key `keep` refuses.
    pub(super) fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        let text = &mut self.text;
        self.entries.retain(|key, iri| {
            let keep = keep(key);
            if !keep {
                *text -= key.len() + iri.as_str().len();
            }
            keep
        });
    }

    /// Keep what an earlier document left only when it fits in `limit`.
    pub(super) fn fit(&mut self, limit: usize) {
        if self.bytes() > limit {
            *self = Self::default();
        }
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.text = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::{InternTable, Iri, TextBudget};

    fn insert(table: &mut InternTable, number: usize, limit: usize) {
        let key = format!("ex:name-{number}");
        let made = table.get_or_try_insert(
            &key,
            &InternTable::default(),
            limit,
            &mut TextBudget::new(usize::MAX),
            || Ok(Iri::parse_owned(format!("http://example.org/{key}")).unwrap()),
        );
        assert_eq!(made.unwrap().as_str(), format!("http://example.org/{key}"));
    }

    #[test]
    fn the_limit_holds_for_any_number_of_iris() {
        for limit in [0, 1, 100, 1000, 5000, 100_000] {
            let mut table = InternTable::default();
            for number in 0..3000 {
                insert(&mut table, number % 1700, limit);
                assert!(table.bytes() <= limit, "{} of {limit}", table.bytes());
            }
            assert_eq!(table.is_empty(), limit < 1000, "{limit}");
        }
    }

    #[test]
    fn a_full_table_starts_again() {
        let mut table = InternTable::default();
        for number in 0..InternTable::MAX_ENTRIES + 1 {
            insert(&mut table, number, usize::MAX);
            let places = (table.entries.capacity() * 8)
                .div_ceil(7)
                .next_power_of_two();
            assert_eq!(table.places, places * InternTable::PLACE);
            assert!(table.bytes() <= InternTable::MAX_BYTES);
        }
        assert_eq!(table.entries.len(), 1);
    }

    #[test]
    fn only_what_fits_or_is_kept_remains() {
        let mut table = InternTable::default();
        for number in 0..10 {
            insert(&mut table, number, usize::MAX);
        }
        table.retain(|key| key.ends_with('7'));
        assert_eq!(table.text, "ex:name-7http://example.org/ex:name-7".len());
        table.fit(table.bytes());
        assert!(!table.is_empty());
        table.fit(table.bytes() - 1);
        assert_eq!((table.is_empty(), table.bytes()), (true, 0));
    }
}
