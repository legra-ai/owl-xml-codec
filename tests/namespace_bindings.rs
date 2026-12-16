use std::{convert::Infallible, num::NonZeroUsize};

use iri_rfc3987::Iri;
use owl_structural_model::{Axiom, Entity, OntologyId};
use owl_xml_codec::{Config, Error, OntologyEvent, read};

fn iri(raw: &str) -> Iri<String> {
    Iri::parse_owned(raw.to_owned()).unwrap()
}

fn config() -> Config {
    Config::new(
        iri("https://example.org/"),
        NonZeroUsize::new(4096).unwrap(),
    )
}

#[tokio::test]
async fn normalized_namespace_declarations_drive_element_and_attribute_resolution() {
    let source = br#"<!DOCTYPE ow:Ontology [<!ENTITY owl 'http://www.w3.org/2002/07/owl#'>]>
<ow:Ontology xmlns:ow="&owl;" xmlns:s="http://www.w3.org/2001/XMLSchema&#45;instance" s:schemaLocation="urn:unused">
    <Declaration xmlns="http://www.w3.org/2002/07/ow&#x6c;#"><Class IRI="urn:entity"/></Declaration>
    <ow:Declaration><ow:Class IRI="urn:next"/></ow:Declaration>
</ow:Ontology>"#;
    let mut events = Vec::new();
    read(source.as_slice(), &config(), async |event| {
        events.push(event);
        Ok::<_, Infallible>(())
    })
    .await
    .unwrap();
    assert_eq!(
        events,
        [
            OntologyEvent::Ontology(OntologyId::anonymous()),
            OntologyEvent::Axiom(Box::new(Axiom::declaration(Entity::class(iri(
                "urn:entity"
            ))))),
            OntologyEvent::Axiom(Box::new(Axiom::declaration(Entity::class(iri("urn:next"))))),
        ]
    );
}

#[tokio::test]
async fn effective_namespaces_keep_ordered_scope_and_reserved_bindings() {
    for source in [
        r#"<Ontology xmlns="http://www.w3.org/2002/07/ow&#108;#"><p:Declaration xmlns:p="http://www.w3.org/2002/07/owl#"><p:Class IRI="urn:entity"/></p:Declaration><p:Declaration><p:Class IRI="urn:outside"/></p:Declaration></Ontology>"#,
        r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#" xmlns:wrong="http://www.w3.org/XML/1998/namespac&#101;"/>"#,
        r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#" xmlns="http://www.w3.org/2002/07/ow&#108;#"/>"#,
        r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#" xmlns:a="http://www.w3.org/2001/XMLSchema-instance" xmlns:b="http://www.w3.org/2001/XMLSchema&#45;instance" a:schemaLocation="urn:a" b:schemaLocation="urn:b"/>"#,
        r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#" xmlns:p=""/>"#,
    ] {
        let result = read(source.as_bytes(), &config(), async |_| {
            Ok::<_, Infallible>(())
        })
        .await;
        assert!(
            matches!(result, Err(Error::Xml(_) | Error::Syntax(_))),
            "{source}: {result:?}"
        );
    }
}
