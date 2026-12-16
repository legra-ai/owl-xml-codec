mod common;

use std::num::NonZeroUsize;

use common::read_all;
use iri_namespace::{ExpansionError, PrefixLabel};
use iri_rfc3987::Iri;
use owl_structural_model::{
    AnnotationSubject, AnnotationValue, Axiom, ClassExpression, Entity, OntologyId, OwlLiteral,
};
use owl_xml_codec::{
    Config, Error, OntologyEvent, OwlXmlWriter, PrefixDeclarationError, WriteLimits,
};

fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}

fn limit(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}

fn config() -> Config {
    Config::new(iri("https://example.org/"), limit(65_536))
}

fn prefix(name: &str, namespace: &str) -> OntologyEvent {
    OntologyEvent::Prefix {
        name: PrefixLabel::try_new(name.to_owned()).unwrap(),
        iri: iri(namespace),
    }
}

async fn write(events: &[OntologyEvent]) -> String {
    let limits = WriteLimits {
        event_bytes: limit(1024),
        prefixes: 4,
    };
    let mut writer = OwlXmlWriter::new(Vec::new(), limits);
    for event in events {
        writer.write_event(event).await.unwrap();
    }
    writer.finish().await.unwrap();
    String::from_utf8(writer.into_inner()).unwrap()
}

#[tokio::test]
async fn writer_abbreviates_declared_namespaces_and_round_trips() {
    let events = [
        OntologyEvent::Ontology(OntologyId::anonymous()),
        prefix("ex", "https://example.org/terms#"),
        prefix("", "urn:default:"),
        OntologyEvent::Axiom(Box::new(Axiom::declaration(Entity::class(iri(
            "https://example.org/terms#Book",
        ))))),
        OntologyEvent::Axiom(Box::new(Axiom::sub_class_of(
            ClassExpression::named(iri("urn:default:1st")),
            ClassExpression::named(iri("https://example.org/terms#Thing")),
        ))),
        OntologyEvent::Axiom(Box::new(Axiom::annotation_assertion(
            iri("https://example.org/terms#seeAlso"),
            AnnotationSubject::Iri(iri("https://example.org/terms#Book")),
            AnnotationValue::Iri(iri("urn:default:target")),
        ))),
    ];
    let xml = write(&events).await;
    assert!(
        xml.contains(r#"<Class abbreviatedIRI="ex:Book"/>"#),
        "{xml}"
    );
    assert!(xml.contains(r#"<Class abbreviatedIRI=":1st"/>"#), "{xml}");
    assert!(xml.contains(r#"<AnnotationProperty abbreviatedIRI="ex:seeAlso"/>"#));
    assert!(
        xml.contains("<AbbreviatedIRI>ex:Book</AbbreviatedIRI>"),
        "{xml}"
    );
    assert!(
        xml.contains("<AbbreviatedIRI>:target</AbbreviatedIRI>"),
        "{xml}"
    );
    assert!(!xml.contains("<IRI>"), "{xml}");
    assert_eq!(read_all(xml.as_bytes(), &config()).await.unwrap(), events);
}

#[tokio::test]
async fn writer_falls_back_to_full_iris_when_no_prefixed_name_exists() {
    let events = [
        OntologyEvent::Ontology(OntologyId::anonymous()),
        prefix("ex", "urn:ex:"),
        // A local part with '/' or a trailing '.' is not SPARQL 1.0 PN_LOCAL,
        // and OWL/XML has no escapes; an empty local part is not PN_LOCAL either.
        OntologyEvent::Axiom(Box::new(Axiom::declaration(Entity::class(iri(
            "urn:ex:a/b",
        ))))),
        OntologyEvent::Axiom(Box::new(Axiom::declaration(Entity::class(iri(
            "urn:ex:end.",
        ))))),
        OntologyEvent::Axiom(Box::new(Axiom::declaration(Entity::class(iri("urn:ex:"))))),
        OntologyEvent::Axiom(Box::new(Axiom::annotation_assertion(
            iri("urn:other:p"),
            AnnotationSubject::Iri(iri("urn:other:s")),
            AnnotationValue::Literal(OwlLiteral::string("v")),
        ))),
    ];
    let xml = write(&events).await;
    for full in [
        r#"<Class IRI="urn:ex:a/b"/>"#,
        r#"<Class IRI="urn:ex:end."/>"#,
        r#"<Class IRI="urn:ex:"/>"#,
        r#"<AnnotationProperty IRI="urn:other:p"/>"#,
        "<IRI>urn:other:s</IRI>",
    ] {
        assert!(xml.contains(full), "missing {full} in {xml}");
    }
    assert!(!xml.contains("abbreviatedIRI"), "{xml}");
    assert_eq!(read_all(xml.as_bytes(), &config()).await.unwrap(), events);
}

#[tokio::test]
async fn reader_expands_sparql_10_local_names_without_escapes() {
    let source = br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#">
      <Prefix name="ex" IRI="urn:ex:"/>
      <Declaration><Class abbreviatedIRI="ex:1a.b-c"/></Declaration>
    </Ontology>"#;
    let events = read_all(source.as_slice(), &config()).await.unwrap();
    assert_eq!(
        events[2],
        OntologyEvent::Axiom(Box::new(Axiom::declaration(Entity::class(iri(
            "urn:ex:1a.b-c"
        )))))
    );
    // SPARQL 1.1 PN_LOCAL escapes and percent forms are not OWL 2 abbreviated IRIs.
    for value in [r"ex:a\/b", "ex:a%20b", "ex:a/b", "nocolon"] {
        let source = format!(
            r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><Prefix name="ex" IRI="urn:ex:"/><Declaration><Class abbreviatedIRI="{value}"/></Declaration></Ontology>"#
        );
        assert!(
            matches!(
                read_all(source.as_bytes(), &config()).await,
                Err(Error::AbbreviatedIri(
                    ExpansionError::InvalidLocalName(_) | ExpansionError::MissingColon
                ))
            ),
            "{value}"
        );
    }
}

#[tokio::test]
async fn reader_refuses_an_identical_prefix_redeclaration() {
    let source = br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#">
      <Prefix name="ex" IRI="urn:ex:"/><Prefix name="ex" IRI="urn:ex:"/>
    </Ontology>"#;
    assert!(matches!(
        read_all(source.as_slice(), &config()).await,
        Err(Error::Prefix(PrefixDeclarationError::Duplicate { label, rebinding: None }))
            if label.as_str() == "ex"
    ));
}
