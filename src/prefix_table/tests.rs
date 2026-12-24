use iri_rfc3987::Iri;

use super::{PrefixDeclarationError, PrefixTable};

const PREFIXES: usize = 1000;

fn label(number: usize) -> String {
    format!("p{number}")
}

/// A table whose prefixes are declared in an order unlike that of their
/// labels.
fn table() -> PrefixTable {
    let mut table = PrefixTable::new(PREFIXES);
    for number in (0..PREFIXES).map(|step| step * 7 % PREFIXES) {
        let iri = Iri::parse_owned(format!("http://example.org/{number}#")).unwrap();
        let label = PrefixTable::label(label(number)).unwrap();
        table.declare(label, iri).unwrap();
    }
    table
}

#[test]
fn many_prefixes_are_searched_in_the_order_of_their_labels() {
    let table = table();
    let labels = table
        .by_label
        .iter()
        .map(|&index| table.namespaces[index].label.as_str());
    assert!(labels.is_sorted());
    for number in 0..PREFIXES {
        let expanded = table.expand(&format!("{}:x", label(number))).unwrap();
        assert_eq!(expanded.as_str(), format!("http://example.org/{number}#x"));
        let abbreviated = table.abbreviate(&expanded).unwrap();
        assert_eq!(abbreviated, (label(number).as_str(), "x"));
    }
    assert!(table.expand("q:x").is_err());
}

#[test]
fn a_repeated_prefix_is_refused_among_many() {
    let mut table = table();
    let iri = Iri::parse_owned("http://example.org/other#".to_owned()).unwrap();
    let repeated = PrefixTable::label(label(500)).unwrap();
    assert!(matches!(
        table.declare(repeated, iri),
        Err(PrefixDeclarationError::Duplicate { .. })
    ));
}
