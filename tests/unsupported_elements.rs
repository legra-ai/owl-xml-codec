//! The error for an element that OWL 2 does not have.

mod common;

use std::num::NonZeroUsize;

use common::read_all;
use owl_xml_codec::{Config, ElementName, Error, OwlXmlReader};

fn config() -> Config {
    Config::without_base(NonZeroUsize::new(1 << 20).unwrap())
}

fn ontology(members: &str) -> String {
    format!("<Ontology xmlns=\"http://www.w3.org/2002/07/owl#\">\n{members}\n</Ontology>")
}

async fn refused(members: &str) -> (ElementName, &'static str, String) {
    let error = read_all(ontology(members).as_bytes(), &config())
        .await
        .unwrap_err();
    let text = error.to_string();
    let Error::UnsupportedElement { name, expected } = error else {
        panic!("{members}: {error:?}");
    };
    (name, expected, text)
}

/// As the OWL API writes a rule.
const RULE: &str = r#"<DLSafeRule>
    <Body><ClassAtom><Class IRI="urn:Cup"/><Variable IRI="urn:swrl:var#x"/></ClassAtom></Body>
    <Head><ClassAtom><Class IRI="urn:Pot"/><Variable IRI="urn:swrl:var#x"/></ClassAtom></Head>
</DLSafeRule>"#;

#[tokio::test]
async fn a_rule_is_refused_by_its_name_and_place() {
    let (name, expected, text) = refused(RULE).await;
    assert_eq!((name.as_str(), name.is_cut()), ("DLSafeRule", false));
    assert_eq!(expected, "an ontology member");
    assert_eq!(
        text,
        "unsupported OWL/XML element <DLSafeRule>: not an ontology member"
    );
    let document = ontology(RULE);
    let mut reader = OwlXmlReader::new(document.as_bytes(), config());
    while let Ok(Some(_)) = reader.next_event().await {}
    assert_eq!(reader.error_position().unwrap().line().get(), 2);
}

#[tokio::test]
async fn the_name_has_no_prefix_and_tells_what_could_stand_there() {
    let prefixed = r#"<o:Other xmlns:o="http://www.w3.org/2002/07/owl#"/>"#;
    assert_eq!(refused(prefixed).await.0.as_str(), "Other");
    let class = r#"<SubClassOf><Thing/><Class IRI="urn:a"/></SubClassOf>"#;
    let (name, expected, _) = refused(class).await;
    assert_eq!((name.as_str(), expected), ("Thing", "a class expression"));
    let (name, expected, _) = refused(r#"<Declaration><Rule IRI="urn:a"/></Declaration>"#).await;
    assert_eq!((name.as_str(), expected), ("Rule", "an entity to declare"));
}

#[tokio::test]
async fn a_long_name_is_cut_between_characters() {
    let whole = "a".repeat(ElementName::MAX_BYTES);
    let (name, ..) = refused(&format!("<{whole}/>")).await;
    assert_eq!((name.as_str(), name.is_cut()), (&*whole, false));
    // The last character that would fit takes two bytes.
    let long = format!("{}\u{e9}{}", &whole[1..], "b".repeat(100_000));
    let (name, _, text) = refused(&format!("<{long}/>")).await;
    assert_eq!((name.as_str(), name.is_cut()), (&whole[1..], true));
    assert!(text.contains(&format!("<{}...>", &whole[1..])), "{text}");
}
