use std::{convert::Infallible, num::NonZeroUsize};

use iri_rfc3987::Iri;
use owl_structural_model::{Axiom, ClassExpression, Entity, OntologyId};
use owl_xml_codec::{Config, Error, OntologyEvent, read};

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
    let mut events = Vec::new();
    read(source.as_slice(), &config(), async |item| {
        events.push(item);
        Ok::<_, Infallible>(())
    })
    .await
    .unwrap();
    assert_eq!(
        events,
        [
            OntologyEvent::Ontology(OntologyId::versioned(
                iri("https://example.org/library/book"),
                iri("https://example.org/library/v1")
            )),
            OntologyEvent::Prefix {
                name: "ex".into(),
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
        r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><Declaration><Class abbreviatedIRI="undeclared:C"/></Declaration></Ontology>"#,
        r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><Declaration><Class IRI="urn:c" abbreviatedIRI="x:C"/></Declaration></Ontology>"#,
    ] {
        assert!(matches!(
            read(source.as_bytes(), &cfg, async |_| Ok::<_, Infallible>(())).await,
            Err(Error::Syntax(_))
        ));
    }
}

#[tokio::test]
async fn refuses_unsupported_axioms_and_limits_prefix_state() {
    let cfg = config().with_state_limits(limit(256), limit(1));
    let unsupported =
        br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><SubAnnotationPropertyOf><AnnotationProperty IRI="urn:p"/><AnnotationProperty IRI="urn:q"/></SubAnnotationPropertyOf></Ontology>"#;
    let prefixes = br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#">
      <Prefix name="one" IRI="urn:one:"/><Prefix name="two" IRI="urn:two:"/>
    </Ontology>"#;
    let duplicate = br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#">
      <Prefix name="one" IRI="urn:one:"/><Prefix name="one" IRI="urn:two:"/>
    </Ontology>"#;
    let sink = async |_| Ok::<_, Infallible>(());
    assert!(matches!(
        read(unsupported.as_slice(), &cfg, sink).await,
        Err(Error::Unsupported(_))
    ));
    assert!(matches!(
        read(prefixes.as_slice(), &cfg, sink).await,
        Err(Error::PrefixLimit { limit: 1 })
    ));
    assert!(matches!(
        read(duplicate.as_slice(), &cfg, sink).await,
        Err(Error::Syntax(_))
    ));
}

#[tokio::test]
async fn stalled_sink_stops_reads_and_event_budget_is_independent() {
    use std::cell::Cell;
    use std::future::{Future, pending};
    use std::pin::{Pin, pin};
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
    let emitted = Cell::new(0);
    let cfg = config().with_state_limits(limit(64), limit(1));
    let mut reader = pin!(read(
        Measured {
            bytes: &xml,
            read: &read_bytes
        },
        &cfg,
        async |_| {
            emitted.set(emitted.get() + 1);
            pending::<Result<(), Infallible>>().await
        }
    ));
    for _ in 0..2 {
        assert!(
            reader
                .as_mut()
                .poll(&mut Context::from_waker(std::task::Waker::noop()))
                .is_pending()
        );
        assert_eq!(emitted.get(), 1);
        assert_eq!(read_bytes.get(), 8192);
    }
    assert!(matches!(
        read(xml.as_slice(), &cfg, async |_| Ok::<_, Infallible>(())).await,
        Err(Error::EventLimit { limit: 64 })
    ));
}

#[tokio::test]
async fn permits_abbreviated_iris_with_an_empty_local_part() {
    let source = br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#">
      <Prefix name="" IRI="https://example.org/terms#"/>
      <Declaration><Class abbreviatedIRI=":"/></Declaration>
    </Ontology>"#;
    let mut result = None;
    read(source.as_slice(), &config(), async |event| {
        if let OntologyEvent::Axiom(axiom) = event {
            result = Some(axiom);
        }
        Ok::<_, Infallible>(())
    })
    .await
    .unwrap();
    assert_eq!(
        result,
        Some(Box::new(Axiom::declaration(Entity::class(iri(
            "https://example.org/terms#"
        )))))
    );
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
            read(source.as_bytes(), &config(), async |_| Ok::<_, Infallible>(
                ()
            ))
            .await,
            Err(Error::Syntax(_))
        ));
    }
}
