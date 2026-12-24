use super::{FREE, InternTable, Iri, TextBudget};

fn insert_key(table: &mut InternTable, key: &str, limit: usize) {
    let made = table.get_or_try_insert(
        key,
        &InternTable::default(),
        limit,
        &mut TextBudget::new(usize::MAX),
        || Ok(Iri::parse_owned(format!("http://example.org/{key}")).unwrap()),
    );
    assert_eq!(made.unwrap().as_str(), format!("http://example.org/{key}"));
}

fn insert(table: &mut InternTable, number: usize, limit: usize) {
    insert_key(table, &format!("ex:name-{number}"), limit);
}

/// The keys compared while looking for `key`, and whether it is found.
fn comparisons(table: &InternTable, key: &str) -> (usize, bool) {
    let mut count = 0;
    let found = table.find(InternTable::hash(key), |known| {
        count += 1;
        known == key
    });
    let found = found.is_some();
    (count, found)
}

#[test]
fn colliding_keys_cost_a_bounded_number_of_comparisons() {
    // One hash for all: no smaller part of it tells these keys apart.
    let hash = InternTable::hash("ex:name-0");
    let keys: Vec<_> = (0..)
        .map(|number| format!("ex:name-{number}"))
        .filter(|key| InternTable::hash(key) == hash)
        .take(4 * InternTable::MAX_PROBE)
        .collect();
    let mut table = InternTable::default();
    for key in &keys {
        insert_key(&mut table, key, usize::MAX);
    }
    assert_eq!(table.count, InternTable::MAX_PROBE);
    for (number, key) in keys.iter().enumerate() {
        let (count, found) = comparisons(&table, key);
        assert!(count <= InternTable::MAX_PROBE, "{count} comparisons");
        assert_eq!(found, number < InternTable::MAX_PROBE);
    }
}

#[test]
fn ordinary_keys_are_remembered() {
    for count in [1, 3, 9, 13, 100, 400, 1500, InternTable::MAX_ENTRIES] {
        let mut table = InternTable::default();
        for number in 0..count {
            insert(&mut table, number, usize::MAX);
        }
        let known = (0..count).filter(|number| comparisons(&table, &format!("ex:name-{number}")).1);
        assert_eq!(known.count(), table.count);
        assert!(
            table.count >= count - count / 100,
            "{} of {count}",
            table.count
        );
    }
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
    let mut before = 0;
    for number in 0..2 * InternTable::MAX_ENTRIES {
        insert(&mut table, number, usize::MAX);
        assert_eq!(table.entries.len(), table.hashes.len());
        assert!(table.hashes.len() <= 2 * InternTable::MAX_ENTRIES);
        assert!(table.bytes() <= InternTable::MAX_BYTES);
        if table.count < before {
            assert_eq!((before, table.count), (InternTable::MAX_ENTRIES, 1));
            return;
        }
        before = table.count;
    }
    panic!("the table never starts again");
}

#[test]
fn only_what_fits_or_is_kept_remains() {
    let mut table = InternTable::default();
    for number in 0..10 {
        insert(&mut table, number, usize::MAX);
    }
    table.retain(|key| key.ends_with('7'));
    assert_eq!(table.text, "ex:name-7http://example.org/ex:name-7".len());
    assert!(comparisons(&table, "ex:name-7").1);
    table.fit(table.bytes());
    assert!(!table.is_empty());
    table.fit(table.bytes() - 1);
    assert_eq!((table.is_empty(), table.bytes()), (true, 0));
}

#[test]
fn no_key_has_the_hash_of_a_free_place() {
    let hashes = (0..100_000).map(|number| InternTable::hash(&number.to_string()));
    assert!(hashes.min() > Some(FREE));
}
