use iri_namespace::{IriPlace, PrefixLabel};
use iri_rfc3987::Iri;

use super::WriterPrefixes;
use crate::PrefixDeclarationError;

fn label(text: &str) -> PrefixLabel<String> {
    PrefixLabel::try_new(text.to_owned()).unwrap()
}

fn iri(text: &str) -> Iri<String> {
    Iri::parse_owned(text.to_owned()).unwrap()
}

fn name(prefixes: &mut WriterPrefixes, text: &str) -> Option<String> {
    let mut bytes = Vec::new();
    prefixes
        .append_name(&iri(text), IriPlace::Object, &mut bytes)
        .then(|| String::from_utf8(bytes).unwrap())
}

#[test]
fn each_of_many_prefixes_gives_names() {
    let mut prefixes = WriterPrefixes::new(1000);
    for number in 0..1000 {
        let namespace = iri(&format!("http://example.org/{number}#"));
        prefixes
            .declare(label(&format!("p{number}")), namespace)
            .unwrap();
    }
    for number in 0..1000 {
        let written = name(&mut prefixes, &format!("http://example.org/{number}#x"));
        assert_eq!(written, Some(format!("p{number}:x")));
    }
}

#[test]
fn a_longer_namespace_declared_later_takes_its_names() {
    let mut prefixes = WriterPrefixes::new(2);
    let text = "http://example.org/a/x";
    prefixes
        .declare(label("short"), iri("http://example.org/"))
        .unwrap();
    // `a/x` is no local name.
    assert_eq!(name(&mut prefixes, text), None);
    prefixes
        .declare(label("long"), iri("http://example.org/a/"))
        .unwrap();
    assert_eq!(name(&mut prefixes, text).as_deref(), Some("long:x"));
}

#[test]
fn a_repeated_label_and_one_too_many_are_refused() {
    let mut prefixes = WriterPrefixes::new(2);
    prefixes.declare(label("a"), iri("urn:a:")).unwrap();
    assert!(matches!(
        prefixes.declare(label("a"), iri("urn:b:")),
        Err(PrefixDeclarationError::Duplicate { .. })
    ));
    prefixes.declare(label("b"), iri("urn:b:")).unwrap();
    assert!(matches!(
        prefixes.declare(label("c"), iri("urn:c:")),
        Err(PrefixDeclarationError::Limit { limit: 2 })
    ));
}
