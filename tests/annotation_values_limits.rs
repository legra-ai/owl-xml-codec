//! Literal identity, explicit blank-node authority and structural bounds.

mod common;

use common::{read_all, read_available, read_until_error};
use iri_rfc3987::Iri;
use owl_structural_model::{
    Annotation, AnnotationValue, Axiom, AxiomAnnotations, BlankNodeId, Entity, OntologyId,
    OwlLiteral,
};
use owl_xml_codec::{Config, Error, OntologyEvent, OwlXmlWriter, WriteError, WriteLimits};
use rdf_structural_model::LanguageTag;
use std::num::NonZeroUsize;
fn iri(s: &str) -> Iri<String> {
    Iri::parse_owned(s.to_owned()).unwrap()
}
fn nz(n: usize) -> NonZeroUsize {
    NonZeroUsize::new(n).unwrap()
}
fn config() -> Config {
    Config::new(iri("urn:base"), nz(65536))
}
fn axiom(value: AnnotationValue) -> Axiom {
    Axiom::declaration(Entity::class(iri("urn:C"))).with_annotations(AxiomAnnotations::new(vec![
        Annotation::new(iri("urn:a"), value),
    ]))
}
async fn events(xml: &[u8], cfg: &Config) -> Result<Vec<OntologyEvent>, Error> {
    read_all(xml, cfg).await
}
async fn encode(a: Axiom) -> Vec<u8> {
    let mut w = OwlXmlWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: nz(65536),
            prefixes: 0,
        },
    );
    w.write_event(&OntologyEvent::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    w.write_event(&OntologyEvent::Axiom(Box::new(a)))
        .await
        .unwrap();
    w.finish().await.unwrap();
    w.into_inner()
}
#[tokio::test]
async fn literal_lexical_metadata_and_blank_scope_survive() {
    let scope = iri("urn:document:one");
    for value in [
        AnnotationValue::Literal(OwlLiteral::string("\r\n\t<&\"")),
        AnnotationValue::Literal(
            OwlLiteral::typed("01", iri("http://www.w3.org/2001/XMLSchema#integer")).unwrap(),
        ),
        AnnotationValue::Literal(OwlLiteral::language_tagged(
            "\rbonjour",
            LanguageTag::try_new("fr-CA".to_owned()).unwrap(),
        )),
        AnnotationValue::AnonymousIndividual(
            BlankNodeId::try_new(scope.clone(), "a".to_owned()).unwrap(),
        ),
    ] {
        let a = axiom(value);
        let xml = encode(a.clone()).await;
        assert_eq!(
            events(&xml, &config().with_blank_node_scope(scope.clone()))
                .await
                .unwrap()[1],
            OntologyEvent::Axiom(Box::new(a))
        );
    }
}
#[tokio::test]
async fn malformed_annotation_values_fail_without_axiom_emission() {
    for value in [
        "<Literal xml:lang=\"\">x</Literal>",
        "<Literal xml:lang=\"en\" datatypeIRI=\"urn:type\">x</Literal>",
        "<Literal datatypeIRI=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#langString\">x</Literal>",
        "<IRI>urn:v</IRI><IRI>urn:extra</IRI>",
        "<AnonymousIndividual nodeID=\"a\"/>",
    ] {
        let xml = format!(
            "<Ontology xmlns=\"http://www.w3.org/2002/07/owl#\"><Declaration><Annotation><AnnotationProperty IRI=\"urn:a\"/>{value}</Annotation><Class IRI=\"urn:C\"/></Declaration></Ontology>"
        );
        let (events, result) = read_until_error(xml.as_bytes(), &config()).await;
        assert!(result.is_err(), "{value}");
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, OntologyEvent::Axiom(_)))
        );
    }
}
#[tokio::test]
async fn structure_limits_are_exact_and_fail_before_complete_input() {
    let xml=b"<Ontology xmlns=\"http://www.w3.org/2002/07/owl#\"><SubClassOf><Class IRI=\"urn:A\"/><ObjectSomeValuesFrom><ObjectProperty IRI=\"urn:p\"/><Class IRI=\"urn:B\"/></ObjectSomeValuesFrom></SubClassOf></Ontology>";
    // Four simultaneous element frames, five axiom nodes including its wrapper.
    assert!(
        events(xml, &config().with_structure_limits(nz(4), nz(5)))
            .await
            .is_ok()
    );
    assert!(matches!(
        events(xml, &config().with_structure_limits(nz(3), nz(5))).await,
        Err(Error::StructureLimit("nesting depth"))
    ));
    assert!(matches!(
        events(xml, &config().with_structure_limits(nz(4), nz(4))).await,
        Err(Error::StructureLimit("axiom nodes"))
    ));
    let (mut tx, rx) = tokio::io::duplex(2048);
    use tokio::io::AsyncWriteExt;
    tx.write_all(&xml[..xml.len() - 25]).await.unwrap();
    let (_, result) = read_available(rx, &config().with_structure_limits(nz(2), nz(5))).await;
    assert!(matches!(result, Err(Error::StructureLimit(_))));
    drop(tx);
}
#[tokio::test]
async fn writer_event_budget_failure_preserves_output_order_across_scopes() {
    let first = axiom(AnnotationValue::AnonymousIndividual(
        BlankNodeId::try_new(iri("urn:one"), "a".to_owned()).unwrap(),
    ));
    let second = axiom(AnnotationValue::AnonymousIndividual(
        BlankNodeId::try_new(iri("urn:two"), "a".to_owned()).unwrap(),
    ));
    let mut w = OwlXmlWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: nz(4096),
            prefixes: 0,
        },
    );
    w.write_event(&OntologyEvent::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    w.write_event(&OntologyEvent::Axiom(Box::new(first)))
        .await
        .unwrap();
    w.write_event(&OntologyEvent::Axiom(Box::new(second)))
        .await
        .unwrap();
    w.finish().await.unwrap();
    let read = events(
        &w.into_inner(),
        &config().with_blank_node_scope(iri("urn:one")),
    )
    .await
    .unwrap();
    assert_eq!(read.len(), 3);
    assert_ne!(read[1], read[2], "equal labels of two scopes stay distinct");
    let mut w = OwlXmlWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: nz(100),
            prefixes: 0,
        },
    );
    w.write_event(&OntologyEvent::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    assert!(matches!(
        w.write_event(&OntologyEvent::Axiom(Box::new(axiom(
            AnnotationValue::Literal(OwlLiteral::string("x".repeat(100)))
        ))))
        .await,
        Err(WriteError::EventLimit { limit: 100 })
    ));
    w.write_event(&OntologyEvent::Import(iri("urn:i")))
        .await
        .unwrap();
    w.finish().await.unwrap();
    assert_eq!(events(&w.into_inner(), &config()).await.unwrap().len(), 2);
}

#[tokio::test]
async fn rdf_blank_labels_that_are_not_nc_names_are_read_refused_and_written_encoded() {
    for label in ["1node", "a:b"] {
        let xml = format!(
            "<Ontology xmlns=\"http://www.w3.org/2002/07/owl#\"><Declaration><Annotation><AnnotationProperty IRI=\"urn:a\"/><AnonymousIndividual nodeID=\"{label}\"/></Annotation><Class IRI=\"urn:C\"/></Declaration></Ontology>"
        );
        assert!(
            events(
                xml.as_bytes(),
                &config().with_blank_node_scope(iri("urn:s"))
            )
            .await
            .is_err()
        );
        if let Ok(v) = BlankNodeId::try_new(iri("urn:s"), label.to_owned()) {
            let mut w = OwlXmlWriter::new(
                Vec::new(),
                WriteLimits {
                    event_bytes: nz(4096),
                    prefixes: 0,
                },
            );
            w.write_event(&OntologyEvent::Ontology(OntologyId::anonymous()))
                .await
                .unwrap();
            w.write_event(&OntologyEvent::Axiom(Box::new(axiom(
                AnnotationValue::AnonymousIndividual(v),
            ))))
            .await
            .unwrap();
            w.finish().await.unwrap();
            let written = w.into_inner();
            let config = config().with_blank_node_scope(iri("urn:s"));
            assert_eq!(events(&written, &config).await.unwrap().len(), 2);
        }
    }
}

#[tokio::test]
async fn scope_authority_is_bounded_before_document_processing() {
    let scope = iri(&format!("urn:{}", "x".repeat(2048)));
    let cfg = config()
        .with_state_limits(nz(128), nz(4))
        .with_blank_node_scope(scope.clone());
    assert!(matches!(
        events(b"", &cfg).await,
        Err(Error::StructureLimit("blank-node scope bytes"))
    ));
    let first = axiom(AnnotationValue::AnonymousIndividual(
        BlankNodeId::try_new(iri("urn:s"), "a".to_owned()).unwrap(),
    ));
    let a = axiom(AnnotationValue::AnonymousIndividual(
        BlankNodeId::try_new(scope, "a".to_owned()).unwrap(),
    ));
    let mut w = OwlXmlWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: nz(256),
            prefixes: 0,
        },
    );
    w.write_event(&OntologyEvent::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    w.write_event(&OntologyEvent::Axiom(Box::new(first)))
        .await
        .unwrap();
    assert!(matches!(
        w.write_event(&OntologyEvent::Axiom(Box::new(a))).await,
        Err(WriteError::EventLimit { limit: 256 })
    ));
}

#[tokio::test]
async fn exact_encoded_annotation_budget_includes_escape_expansion() {
    let a = axiom(AnnotationValue::Literal(OwlLiteral::string(
        "<&>\"'".repeat(8),
    )));
    let full = encode(a.clone()).await;
    let start = full.iter().position(|v| *v == b'\n').unwrap() + 1;
    let count = full.len() - start - b"</Ontology>\n".len();
    for (limit, ok) in [(count, true), (count - 1, false)] {
        let mut w = OwlXmlWriter::new(
            Vec::new(),
            WriteLimits {
                event_bytes: nz(limit),
                prefixes: 0,
            },
        );
        w.write_event(&OntologyEvent::Ontology(OntologyId::anonymous()))
            .await
            .unwrap();
        let result = w
            .write_event(&OntologyEvent::Axiom(Box::new(a.clone())))
            .await;
        if ok {
            result.unwrap();
            w.finish().await.unwrap();
            assert_eq!(w.into_inner(), full);
        } else {
            assert!(matches!(result,Err(WriteError::EventLimit{limit:l}) if l==limit));
        }
    }
}
