mod common;

use common::read_all;
use std::num::NonZeroUsize;

use iri_namespace::{ExpansionError, PrefixLabel};
use iri_rfc3987::Iri;
use owl_structural_model::{Axiom, ClassExpression, Entity, OntologyId};
use owl_xml_codec::{Config, Error, OntologyEvent, OwlXmlReader, PrefixDeclarationError};

fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.into()).unwrap()
}

fn limit(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}

fn config() -> Config {
    Config::new(iri("https://example.org/"), limit(65_536))
}

#[tokio::test]
async fn streams_ontology_identity_imports_and_shared_axioms() {
    let source = br#"<o:Ontology xmlns:o="http://www.w3.org/2002/07/owl#" xml:base="library/" ontologyIRI="book" versionIRI="v1">
        <o:Prefix name="ex" IRI="https://example.org/terms#"/>
        <o:Import xml:base="../">common</o:Import>
        <o:Declaration><o:Class abbreviatedIRI="ex:Book"/></o:Declaration>
        <o:SubClassOf><o:Class abbreviatedIRI="ex:Book"/><o:Class IRI="Thing"/></o:SubClassOf>
    </o:Ontology>"#;
    let events = read_all(source.as_slice(), &config()).await.unwrap();
    assert_eq!(
        events,
        [
            OntologyEvent::Ontology(OntologyId::versioned(
                iri("https://example.org/library/book"),
                iri("https://example.org/library/v1")
            )),
            OntologyEvent::Prefix {
                name: PrefixLabel::try_new("ex".to_owned()).unwrap(),
                iri: iri("https://example.org/terms#")
            },
            OntologyEvent::Import(iri("https://example.org/common")),
            OntologyEvent::Axiom(Box::new(Axiom::declaration(Entity::class(iri(
                "https://example.org/terms#Book"
            ))))),
            OntologyEvent::Axiom(Box::new(Axiom::sub_class_of(
                ClassExpression::named(iri("https://example.org/terms#Book")),
                ClassExpression::named(iri("https://example.org/library/Thing"))
            ))),
        ]
    );
}

#[tokio::test]
async fn checks_namespace_arity_and_unknown_prefixes() {
    let cfg = config();
    for source in [
        r#"<Ontology xmlns="urn:wrong"/>"#,
        r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><SubClassOf><Class IRI="urn:c"/></SubClassOf></Ontology>"#,
        r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><Declaration><Class IRI="urn:c" abbreviatedIRI="x:C"/></Declaration></Ontology>"#,
    ] {
        assert!(matches!(
            read_all(source.as_bytes(), &cfg).await,
            Err(Error::Syntax(_))
        ));
    }
    let undeclared = r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><Declaration><Class abbreviatedIRI="undeclared:C"/></Declaration></Ontology>"#;
    assert!(matches!(
        read_all(undeclared.as_bytes(), &cfg).await,
        Err(Error::AbbreviatedIri(ExpansionError::UnknownPrefix { prefix })) if prefix == "undeclared"
    ));
}

#[tokio::test]
async fn refuses_unsupported_ontology_members_and_limits_prefix_state() {
    let cfg = config().with_state_limits(limit(256), limit(1));
    let unsupported =
        br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><OtherOntologyMember/></Ontology>"#;
    let prefixes = br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#">
      <Prefix name="one" IRI="urn:one:"/><Prefix name="two" IRI="urn:two:"/>
    </Ontology>"#;
    let duplicate = br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#">
      <Prefix name="one" IRI="urn:one:"/><Prefix name="one" IRI="urn:two:"/>
    </Ontology>"#;
    assert!(matches!(
        read_all(unsupported.as_slice(), &cfg).await,
        Err(Error::Unsupported(_))
    ));
    assert!(matches!(
        read_all(prefixes.as_slice(), &cfg).await,
        Err(Error::Prefix(PrefixDeclarationError::Limit { limit: 1 }))
    ));
    assert!(matches!(
        read_all(duplicate.as_slice(), &cfg).await,
        Err(Error::Prefix(PrefixDeclarationError::Duplicate { label, .. })) if label.as_str() == "one"
    ));
}

#[tokio::test]
async fn a_caller_that_stops_pulling_stops_reads_and_event_budget_is_independent() {
    use std::cell::Cell;
    use std::pin::Pin;
    use std::task::{Context, Poll};
    use tokio::io::{AsyncRead, ReadBuf};

    struct Measured<'a> {
        bytes: &'a [u8],
        read: &'a Cell<usize>,
    }

    impl AsyncRead for Measured<'_> {
        fn poll_read(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            output: &mut ReadBuf<'_>,
        ) -> Poll<std::io::Result<()>> {
            let before = output.filled().len();
            let result = Pin::new(&mut self.bytes).poll_read(cx, output);
            self.read
                .set(self.read.get() + output.filled().len() - before);
            result
        }
    }

    let mut xml = br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#">"#.to_vec();
    xml.extend(std::iter::repeat_n(b' ', 16_384));
    xml.extend_from_slice(b"</Ontology>");
    let read_bytes = Cell::new(0);
    let cfg = config().with_state_limits(limit(64), limit(1));
    let mut reader = OwlXmlReader::new(
        Measured {
            bytes: &xml,
            read: &read_bytes,
        },
        cfg.clone(),
    );
    assert!(reader.next_event().await.unwrap().is_some());
    assert_eq!(read_bytes.get(), 8192);
    tokio::task::yield_now().await;
    assert_eq!(read_bytes.get(), 8192);
    assert!(matches!(
        read_all(xml.as_slice(), &cfg).await,
        Err(Error::EventLimit { limit: 64 })
    ));
}

#[tokio::test]
async fn refuses_abbreviated_iris_with_an_empty_local_part() {
    // OWL 2 `abbreviatedIRI` is SPARQL 1.0 `PNAME_LN`, whose `PN_LOCAL` is never empty.
    let source = br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#">
      <Prefix name="" IRI="https://example.org/terms#"/>
      <Declaration><Class abbreviatedIRI=":"/></Declaration>
    </Ontology>"#;
    assert!(matches!(
        read_all(source.as_slice(), &config()).await,
        Err(Error::AbbreviatedIri(ExpansionError::InvalidLocalName(_)))
    ));
}

#[tokio::test]
async fn unicode_abbreviations_enforce_distinct_prefix_and_local_boundaries() {
    for (name, value) in [
        ("_é", "_é:name"),
        ("é.", "é.:name"),
        ("é", "é:.name"),
        ("é", "é:na:me"),
        ("é", "é:nom."),
    ] {
        let source = format!(
            r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#">
            <Prefix name="{name}" IRI="urn:namespace:"/>
            <Declaration><Class abbreviatedIRI="{value}"/></Declaration>
        </Ontology>"#
        );
        assert!(matches!(
            read_all(source.as_bytes(), &config()).await,
            Err(Error::Prefix(PrefixDeclarationError::InvalidName(_))
                | Error::AbbreviatedIri(ExpansionError::InvalidLocalName(_)))
        ));
    }
}

#[tokio::test]
async fn a_failed_reader_yields_no_further_events() {
    let source = br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><Unknown/></Ontology>"#;
    let mut reader = OwlXmlReader::new(source.as_slice(), config());
    assert!(matches!(
        reader.next_event().await,
        Ok(Some(OntologyEvent::Ontology(_)))
    ));
    assert!(reader.next_event().await.is_err());
    assert!(matches!(reader.next_event().await, Err(Error::Failed)));
}
