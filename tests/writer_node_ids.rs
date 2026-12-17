//! Anonymous individuals of any label or scope get distinct NCName node IDs.

mod common;

use std::num::NonZeroUsize;

use common::read_all;
use iri_rfc3987::Iri;
use owl_structural_model::{Axiom, BlankNodeId, ClassExpression, Individual, OntologyId};
use owl_xml_codec::{Config, OntologyEvent, OwlXmlWriter, WriteLimits};

fn iri(raw: &str) -> Iri<String> {
    Iri::parse_owned(raw.to_owned()).unwrap()
}

fn assertion(scope: &str, label: &str) -> OntologyEvent {
    let individual = BlankNodeId::try_new(iri(scope), label.to_owned()).unwrap();
    OntologyEvent::Axiom(Box::new(Axiom::class_assertion(
        ClassExpression::named(iri("urn:C")),
        Individual::Anonymous(individual),
    )))
}

async fn write(nodes: &[(&str, &str)]) -> String {
    let limits = WriteLimits {
        event_bytes: NonZeroUsize::new(512).unwrap(),
        prefixes: 0,
    };
    let mut writer = OwlXmlWriter::new(Vec::new(), limits);
    writer
        .write_event(&OntologyEvent::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    for (scope, label) in nodes {
        writer.write_event(&assertion(scope, label)).await.unwrap();
    }
    writer.finish().await.unwrap();
    String::from_utf8(writer.into_inner()).unwrap()
}

fn node_ids(document: &str) -> Vec<&str> {
    document
        .split("nodeID=\"")
        .skip(1)
        .map(|rest| &rest[..rest.find('"').unwrap()])
        .collect()
}

#[tokio::test]
async fn encodes_labels_that_are_not_ncnames_or_belong_to_another_scope() {
    let document = write(&[
        ("urn:d", "plain"),
        ("urn:d", "02"),
        ("urn:d", "b7_x"),
        ("urn:d", "b7_f"),
        ("urn:e", "plain"),
    ])
    .await;
    assert_eq!(
        node_ids(&document),
        [
            "plain",
            "b3032",
            "b7_x",
            "b62375f66",
            "b75726e3a65_706c61696e"
        ]
    );
}

#[tokio::test]
async fn distinct_individuals_never_share_a_node_id_after_a_round_trip() {
    // Plain NCNames that look like encodings, labels that are not NCNames,
    // and equal labels in other scopes.
    let nodes = [
        ("urn:d", "plain"),
        ("urn:d", "02"),
        ("urn:d", "b3032"),
        ("urn:d", "b75726e3a65_706c61696e"),
        ("urn:e", "plain"),
        ("urn:e", "02"),
        ("urn:d", "b"),
        ("urn:d", "bx"),
        ("urn:d", "02"),
        ("urn:e", "plain"),
    ];
    let document = write(&nodes).await;
    let config = Config::new(iri("urn:base"), NonZeroUsize::new(4096).unwrap())
        .with_blank_node_scope(iri("urn:read"));
    let axioms: Vec<_> = read_all(document.as_bytes(), &config)
        .await
        .unwrap()
        .into_iter()
        .filter(|event| matches!(event, OntologyEvent::Axiom(_)))
        .collect();
    assert_eq!(axioms.len(), nodes.len());
    for (left, left_node) in nodes.iter().enumerate() {
        for (right, right_node) in nodes.iter().enumerate() {
            assert_eq!(
                axioms[left] == axioms[right],
                left_node == right_node,
                "nodes {left} and {right}: {document}"
            );
        }
    }
}
