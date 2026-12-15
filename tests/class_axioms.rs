use std::{convert::Infallible, num::NonZeroUsize};

use iri_rfc3987::Iri;
use owl_structural_model::{Axiom, ClassExpression, OntologyId};
use owl_xml_codec::{Config, Error, OntologyEvent, OwlXmlWriter, WriteLimits, read};

fn size(n: usize) -> NonZeroUsize {
    NonZeroUsize::new(n).unwrap()
}

fn iri(raw: &str) -> Iri<String> {
    Iri::parse_owned(raw.to_owned()).unwrap()
}

fn class(raw: &str) -> ClassExpression {
    ClassExpression::named(iri(raw))
}

fn config() -> Config {
    Config::new(iri("https://example.org/"), size(4096))
}

#[tokio::test]
async fn reads_class_lists_in_source_order_with_expanded_iris() {
    let source = br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#" xml:base="vocab/">
      <Prefix name="ex" IRI="urn:class:"/>
      <EquivalentClasses><Class abbreviatedIRI="ex:B"/><Class IRI="A"/><Class abbreviatedIRI="ex:B"/></EquivalentClasses>
      <DisjointClasses><Class IRI="urn:A"/><Class IRI="urn:B"/><Class IRI="urn:C"/></DisjointClasses>
      <DisjointUnion><Class IRI="urn:Head"/><Class IRI="urn:B"/><Class IRI="urn:A"/></DisjointUnion>
    </Ontology>"#;
    let mut events = Vec::new();
    read(source.as_slice(), &config(), async |event| {
        events.push(event);
        Ok::<_, Infallible>(())
    })
    .await
    .unwrap();
    let OntologyEvent::Axiom(equivalent) = &events[2] else {
        panic!("expected axiom");
    };
    let Axiom::EquivalentClasses { classes, .. } = equivalent.as_ref() else {
        panic!("expected EquivalentClasses");
    };
    assert_eq!(
        classes.as_slice(),
        &[
            class("urn:class:B"),
            class("https://example.org/vocab/A"),
            class("urn:class:B")
        ]
    );
    assert_eq!(
        events[3],
        OntologyEvent::Axiom(Box::new(
            Axiom::disjoint_classes(vec![class("urn:A"), class("urn:B"), class("urn:C")]).unwrap()
        ))
    );
    assert_eq!(
        events[4],
        OntologyEvent::Axiom(Box::new(
            Axiom::disjoint_union(iri("urn:Head"), vec![class("urn:B"), class("urn:A")]).unwrap()
        ))
    );
    assert_eq!(events.len(), 5);
}

#[tokio::test]
async fn rejects_under_arity_and_wrong_operand_elements() {
    for (axiom, wrong_element) in [
        (
            r#"<EquivalentClasses><Class IRI="urn:a"/></EquivalentClasses>"#,
            false,
        ),
        ("<DisjointClasses/>", false),
        (
            r#"<DisjointUnion><Class IRI="urn:head"/><Class IRI="urn:a"/></DisjointUnion>"#,
            false,
        ),
        (
            r#"<DisjointUnion><ObjectProperty IRI="urn:head"/><Class IRI="urn:a"/><Class IRI="urn:b"/></DisjointUnion>"#,
            true,
        ),
    ] {
        let source =
            format!("<Ontology xmlns=\"http://www.w3.org/2002/07/owl#\">{axiom}</Ontology>");
        let result = read(source.as_bytes(), &config(), async |_| {
            Ok::<_, Infallible>(())
        })
        .await;
        assert!(
            if wrong_element {
                matches!(result, Err(Error::Unsupported(_)))
            } else {
                matches!(result, Err(Error::Syntax(_)))
            },
            "{axiom}: {result:?}"
        );
    }
}

#[tokio::test]
async fn writes_named_class_lists_without_deduplicating_occurrences() {
    let events = [
        OntologyEvent::Ontology(OntologyId::anonymous()),
        OntologyEvent::Axiom(Box::new(
            Axiom::equivalent_classes(vec![class("urn:b"), class("urn:a"), class("urn:b")])
                .unwrap(),
        )),
        OntologyEvent::Axiom(Box::new(
            Axiom::disjoint_classes(vec![class("urn:x"), class("urn:y")]).unwrap(),
        )),
        OntologyEvent::Axiom(Box::new(
            Axiom::disjoint_union(iri("urn:head"), vec![class("urn:y"), class("urn:x")]).unwrap(),
        )),
    ];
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
    let xml = std::str::from_utf8(&output).unwrap();
    assert!(xml.contains(r#"<EquivalentClasses><Class IRI="urn:b"/><Class IRI="urn:a"/><Class IRI="urn:b"/></EquivalentClasses>"#));
    assert!(xml.contains(r#"<DisjointUnion><Class IRI="urn:head"/><Class IRI="urn:y"/><Class IRI="urn:x"/></DisjointUnion>"#));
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
async fn operand_budget_works_before_xml_closes_and_excludes_union_head() {
    use std::task::Poll;
    use tokio::io::{AsyncWriteExt, duplex};

    let (mut input, source) = duplex(256);
    input.write_all(br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><DisjointUnion><Class IRI="urn:head"/><Class IRI="urn:a"/><Class IRI="urn:b"/><Class IRI="urn:c"/>"#).await.unwrap();
    let config = config().with_class_operand_limit(size(2));
    let mut seen = 0;
    {
        let mut reader = std::pin::pin!(read(source, &config, async |_| {
            seen += 1;
            Ok::<_, Infallible>(())
        }));
        std::future::poll_fn(|cx| {
            assert!(matches!(
                reader.as_mut().poll(cx),
                Poll::Ready(Err(Error::ClassOperandLimit { limit: 2 }))
            ));
            Poll::Ready(())
        })
        .await;
    }
    assert_eq!(seen, 1);

    let exact = br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><DisjointUnion><Class IRI="urn:head"/><Class IRI="urn:a"/><Class IRI="urn:b"/></DisjointUnion></Ontology>"#;
    read(exact.as_slice(), &config, async |_| Ok::<_, Infallible>(()))
        .await
        .unwrap();
}
