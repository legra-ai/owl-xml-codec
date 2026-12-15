use std::{convert::Infallible, num::NonZeroUsize};

use iri_rfc3987::Iri;
use owl_structural_model::{Axiom, ObjectPropertyExpression, OntologyId};
use owl_xml_codec::{Config, Error, OntologyEvent, OwlXmlWriter, WriteLimits, read};

type Builder = fn(ObjectPropertyExpression) -> Axiom;

const CHARACTERISTICS: [(&str, Builder); 7] = [
    (
        "FunctionalObjectProperty",
        Axiom::functional_object_property,
    ),
    (
        "InverseFunctionalObjectProperty",
        Axiom::inverse_functional_object_property,
    ),
    ("ReflexiveObjectProperty", Axiom::reflexive_object_property),
    (
        "IrreflexiveObjectProperty",
        Axiom::irreflexive_object_property,
    ),
    ("SymmetricObjectProperty", Axiom::symmetric_object_property),
    (
        "AsymmetricObjectProperty",
        Axiom::asymmetric_object_property,
    ),
    (
        "TransitiveObjectProperty",
        Axiom::transitive_object_property,
    ),
];

fn size(n: usize) -> NonZeroUsize {
    NonZeroUsize::new(n).unwrap()
}

fn iri(raw: &str) -> Iri<String> {
    Iri::parse_owned(raw.to_owned()).unwrap()
}

fn config() -> Config {
    Config::new(iri("https://example.org/"), size(4096))
}

#[tokio::test]
async fn reads_all_characteristics_with_named_and_inverse_properties() {
    for (tag, build) in CHARACTERISTICS {
        let input = format!(
            r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><Prefix name="p" IRI="urn:prop:"/>
            <{tag}><ObjectProperty abbreviatedIRI="p:first"/></{tag}>
            <{tag}><ObjectInverseOf xml:base="inverse/"><ObjectProperty IRI="second"/></ObjectInverseOf></{tag}>
            </Ontology>"#
        );
        let mut events = Vec::new();
        read(input.as_bytes(), &config(), async |event| {
            events.push(event);
            Ok::<_, Infallible>(())
        })
        .await
        .unwrap();
        assert!(matches!(events[0], OntologyEvent::Ontology(_)));
        assert!(matches!(events[1], OntologyEvent::Prefix { .. }));
        assert_eq!(
            &events[2..],
            &[
                OntologyEvent::Axiom(Box::new(build(ObjectPropertyExpression::named(iri(
                    "urn:prop:first"
                ))))),
                OntologyEvent::Axiom(Box::new(build(ObjectPropertyExpression::inverse_of(iri(
                    "https://example.org/inverse/second"
                ))))),
            ],
            "{tag}"
        );
    }
}

#[tokio::test]
async fn writes_all_characteristics_with_named_and_inverse_properties() {
    let mut events = vec![OntologyEvent::Ontology(OntologyId::anonymous())];
    for (_, build) in CHARACTERISTICS {
        for property in [
            ObjectPropertyExpression::named(iri("urn:first")),
            ObjectPropertyExpression::inverse_of(iri("urn:second")),
        ] {
            events.push(OntologyEvent::Axiom(Box::new(build(property))));
        }
    }

    let mut writer = OwlXmlWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: size(256),
            prefixes: 0,
        },
    );
    for event in &events {
        writer.write_event(event).await.unwrap();
    }
    writer.finish().await.unwrap();
    let output = writer.into_inner();
    let text = std::str::from_utf8(&output).unwrap();
    for (tag, _) in CHARACTERISTICS {
        assert!(text.contains(&format!(
            r#"<{tag}><ObjectProperty IRI="urn:first"/></{tag}>"#
        )));
        assert!(text.contains(&format!(r#"<{tag}><ObjectInverseOf><ObjectProperty IRI="urn:second"/></ObjectInverseOf></{tag}>"#)));
    }

    let mut decoded = Vec::new();
    read(output.as_slice(), &config(), async |event| {
        decoded.push(event);
        Ok::<_, Infallible>(())
    })
    .await
    .unwrap();
    assert_eq!(decoded, events);
}

#[tokio::test]
async fn rejects_wrong_element_or_arity_without_emitting_an_axiom() {
    for operand in [
        "",
        r#"<ObjectProperty IRI="urn:p"/><ObjectProperty IRI="urn:q"/>"#,
        "<ObjectInverseOf/>",
        r#"<ObjectInverseOf><ObjectProperty IRI="urn:p"/><ObjectProperty IRI="urn:q"/></ObjectInverseOf>"#,
        r#"<ObjectInverseOf><ObjectInverseOf><ObjectProperty IRI="urn:p"/></ObjectInverseOf></ObjectInverseOf>"#,
        r#"<Class IRI="urn:p"/>"#,
    ] {
        let input = format!(
            r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><FunctionalObjectProperty>{operand}</FunctionalObjectProperty></Ontology>"#
        );
        let mut events = Vec::new();
        let result = read(input.as_bytes(), &config(), async |event| {
            events.push(event);
            Ok::<_, Infallible>(())
        })
        .await;
        assert!(
            matches!(result, Err(Error::Syntax(_))),
            "{operand}: {result:?}"
        );
        assert!(matches!(events.as_slice(), [OntologyEvent::Ontology(_)]));
    }
}
