//! What a DOCTYPE may hold, as XML 1.0 says, without fetching anything.

mod common;

use std::num::NonZeroUsize;

use common::read_all;
use iri_rfc3987::Iri;
use owl_structural_model::{AnnotationValue, Axiom, Entity, EntityKind};
use owl_xml_codec::{Config, Error, OntologyEvent};

const OWL: &str = "http://www.w3.org/2002/07/owl#";

fn iri(text: &str) -> Iri<String> {
    Iri::parse_owned(text.to_owned()).unwrap()
}

async fn read(document: &str) -> Result<Vec<OntologyEvent>, Error> {
    let config = Config::new(
        iri("https://example.org/doc"),
        NonZeroUsize::new(1 << 20).unwrap(),
    );
    read_all(document.as_bytes(), &config).await
}

/// The document of one annotation, whose literal is `content`.
fn document(doctype: &str, content: &str) -> String {
    format!(
        "{doctype}<Ontology xmlns=\"{OWL}\"><Annotation><AnnotationProperty IRI=\"urn:p\"/>\
         <Literal>{content}</Literal></Annotation></Ontology>"
    )
}

fn literal(events: &[OntologyEvent]) -> &str {
    let Some(OntologyEvent::OntologyAnnotation(annotation)) = events.last() else {
        panic!("{events:?}");
    };
    let AnnotationValue::Literal(literal) = annotation.value() else {
        panic!("a literal");
    };
    literal.lexical()
}

/// The text of the literal, with `subset` in the DOCTYPE.
async fn text(subset: &str, content: &str) -> Result<String, Error> {
    let events = read(&document(
        &format!("<!DOCTYPE Ontology [{subset}]>"),
        content,
    ))
    .await?;
    Ok(literal(&events).to_owned())
}

#[tokio::test]
async fn comments_instructions_and_other_declarations_are_passed() {
    let subset = "\n<!-- ]> <!ENTITY a 'no'> \" ' --><!---->\n<?p ]> \" ?><?q?>\
        <!ELEMENT Ontology (Prefix | x:y)*><!ELEMENT Prefix EMPTY>\
        <!NOTATION n SYSTEM \"]>\"><!NOTATION m PUBLIC '-//X//EN'>\
        <!ATTLIST Prefix name CDATA #REQUIRED IRI CDATA #IMPLIED>\
        <!ENTITY a 'yes' >\n";
    assert_eq!(text(subset, "&a;").await.unwrap(), "yes");
}

#[tokio::test]
async fn text_that_is_no_declaration_is_refused() {
    for subset in [
        "x",
        "<!-- a -- b -->",
        "<!OTHER a>",
        "<!ENTITY a>",
        "<!ENTITY a '%b;'>",
        "<!ENTITY a 'x & y'>",
        "<!ENTITY a '&a;'>",
        "<!ATTLIST a b OTHER #IMPLIED>",
        "<!ATTLIST a b CDATA '&later;'><!ENTITY later 'x'>",
    ] {
        let result = text(subset, "x").await;
        assert!(
            matches!(result, Err(Error::Syntax(_) | Error::Xml(_))),
            "{subset}: {result:?}"
        );
    }
}

#[tokio::test]
async fn entities_are_declared_as_xml_says() {
    let subset = "<!ENTITY a '1&b;&#38;#60;'><!ENTITY b '&amp;2'><!ENTITY a '<x/>'>\
        <!ENTITY lt '&#38;#60;'><!ENTITY gt '&#62;'>";
    assert_eq!(text(subset, "&a;&lt;&gt;").await.unwrap(), "1&2<<>");
    assert!(text("<!ENTITY lt 'x'>", "x").await.is_err());
}

#[tokio::test]
async fn an_entity_that_cannot_be_used_is_refused_where_it_is_used() {
    let subset = "<!ENTITY m '<b/>'><!ENTITY n '&m;'><!ENTITY e SYSTEM 'file:///etc/passwd'>\
        <!ENTITY f '&e;'><!ENTITY p PUBLIC 'x' 'y' NDATA z>";
    assert_eq!(text(subset, "x").await.unwrap(), "x");
    for name in ["m", "n"] {
        let result = text(subset, &format!("&{name};")).await;
        assert!(matches!(result, Err(Error::Unsupported(_))), "{result:?}");
    }
    for (used, external) in [("e", "e"), ("f", "e"), ("p", "p")] {
        match text(subset, &format!("&{used};")).await {
            Err(Error::ExternalEntity { name }) => assert_eq!(name, external),
            other => panic!("{used}: {other:?}"),
        }
    }
}

#[tokio::test]
async fn an_external_dtd_is_passed_and_never_fetched() {
    for id in [
        "SYSTEM \"file:///etc/passwd\"",
        "PUBLIC '-//X//EN' 'http://www.w3.org/2009/09/owl2-xml.dtd'",
        "SYSTEM 'a[]>b' [<!ENTITY a 'x'>]",
    ] {
        let doctype = format!("<!DOCTYPE Ontology {id} >");
        assert_eq!(literal(&read(&document(&doctype, "x")).await.unwrap()), "x");
        for unknown in [
            document(&doctype, "&other;"),
            document(&doctype, "x").replace("urn:p", "urn:&other;"),
        ] {
            let error = read(&unknown).await.unwrap_err();
            assert!(matches!(error, Error::ExternalSubset), "{error:?}");
        }
    }
}

/// XML 1.0 section 5.1.
#[tokio::test]
async fn declarations_after_a_parameter_entity_do_not_count() {
    let subset = "<!ENTITY % p SYSTEM 'urn:x'><!ENTITY a '1'>%p;<!ENTITY b '2'>";
    assert_eq!(text(subset, "&a;").await.unwrap(), "1");
    assert!(matches!(
        text(subset, "&b;").await,
        Err(Error::ExternalSubset)
    ));
    let standalone = document(&format!("<!DOCTYPE Ontology [{subset}]>"), "&b;");
    let standalone = format!("<?xml version='1.0' standalone='yes'?>{standalone}");
    assert_eq!(literal(&read(&standalone).await.unwrap()), "2");
    let subset = "<!ENTITY % p 'x'>%p;<!ATTLIST Literal xml:lang CDATA 'en'>";
    assert!(matches!(
        text(subset, "x").await,
        Err(Error::Unsupported(_))
    ));
}

/// The defaults of an empty and of an open element, a namespace among them.
/// White space of an entity in an attribute is a space, and the spaces of an
/// attribute that is not `CDATA` do not count.
#[tokio::test]
async fn attributes_are_as_their_declarations_say() {
    let source = "<!DOCTYPE Ontology [<!ENTITY n 'https://example.org/n'><!ENTITY s '&#10;'>\
        <!ATTLIST Ontology xmlns CDATA #FIXED 'http://www.w3.org/2002/07/owl#' \
         ontologyIRI NMTOKEN #IMPLIED xml:base CDATA '&n;/'>\
        <!ATTLIST Class IRI CDATA 'default'>]>\
        <Ontology ontologyIRI='&s; urn:o&#x20;'>\
        <Prefix name='p' IRI='urn:?a&amp;b'/>\
        <Declaration><Class/></Declaration><Declaration><Class IRI='own'></Class></Declaration>\
        </Ontology>";
    let events = read(source).await.unwrap();
    let OntologyEvent::Ontology(ontology) = &events[0] else {
        panic!("{events:?}");
    };
    assert!(format!("{ontology:?}").contains("\"o\""), "{ontology:?}");
    assert!(matches!(&events[1], OntologyEvent::Prefix { iri, .. } if iri.as_str() == "urn:?a&b"));
    for (event, name) in events[2..].iter().zip(["default", "own"]) {
        let class = Entity::new(
            EntityKind::Class,
            iri(&format!("https://example.org/n/{name}")),
        );
        assert_eq!(
            event,
            &OntologyEvent::Axiom(Box::new(Axiom::declaration(class)))
        );
    }
}
