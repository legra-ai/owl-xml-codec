use std::{
    convert::Infallible,
    io,
    num::NonZeroUsize,
    pin::Pin,
    task::{Context, Poll},
};

use iri_rfc3987::Iri;
use owl_structural_model::{Axiom, ClassExpression, Entity, EntityKind, OntologyId};
use owl_xml_codec::{Config, OntologyEvent, OwlXmlWriter, WriteError, WriteLimits, read};
use tokio::io::{AsyncReadExt, AsyncWrite, duplex};

fn limit(n: usize) -> NonZeroUsize {
    NonZeroUsize::new(n).unwrap()
}

fn iri(raw: &str) -> Iri<String> {
    Iri::parse_owned(raw.to_owned()).unwrap()
}

fn limits(event_bytes: usize, prefixes: usize) -> WriteLimits {
    WriteLimits {
        event_bytes: limit(event_bytes),
        prefixes,
    }
}

fn prefix(name: &str, namespace: &str) -> OntologyEvent {
    OntologyEvent::Prefix {
        name: name.into(),
        iri: iri(namespace),
    }
}

#[tokio::test]
async fn round_trips_supported_events_and_xml_escaping() {
    let mut events = vec![
        OntologyEvent::Ontology(OntologyId::versioned(
            iri("https://example.org/ont?a=b&c=d"),
            iri("urn:v2"),
        )),
        prefix("", "https://example.org/vocab#"),
        OntologyEvent::Import(iri("https://example.org/import?lang=fr&noun=clé")),
    ];
    for kind in [
        EntityKind::Class,
        EntityKind::Datatype,
        EntityKind::ObjectProperty,
        EntityKind::DataProperty,
        EntityKind::AnnotationProperty,
        EntityKind::NamedIndividual,
    ] {
        events.push(OntologyEvent::Axiom(Box::new(Axiom::declaration(
            Entity::new(kind, iri("https://example.org/id?name=é&kind=1")),
        ))));
    }
    events.push(OntologyEvent::Axiom(Box::new(Axiom::sub_class_of(
        ClassExpression::named(iri("urn:sub")),
        ClassExpression::named(iri("urn:sup")),
    ))));
    let mut writer = OwlXmlWriter::new(Vec::new(), limits(256, 1));
    for event in &events {
        writer.write_event(event).await.unwrap();
    }
    writer.finish().await.unwrap();
    let encoded = writer.into_inner();
    let xml = str::from_utf8(&encoded).unwrap();
    assert!(xml.contains(r#"ontologyIRI="https://example.org/ont?a=b&amp;c=d""#));
    assert!(xml.contains("<Import>https://example.org/import?lang=fr&amp;noun=clé</Import>"));
    assert!(xml.contains(r#"<Class IRI="https://example.org/id?name=é&amp;kind=1"/>"#));
    let cfg = Config::new(iri("https://irrelevant.example/other/"), limit(4096));
    let mut decoded = Vec::new();
    read(encoded.as_slice(), &cfg, async |event| {
        decoded.push(event);
        Ok::<_, Infallible>(())
    })
    .await
    .unwrap();
    assert_eq!(decoded, events);
}

#[tokio::test]
async fn rejects_order_prefix_and_limit_violations_before_output() {
    let mut writer = OwlXmlWriter::new(Vec::new(), limits(65, 1));
    assert!(matches!(writer.finish().await, Err(WriteError::Order)));
    assert!(matches!(
        writer.write_event(&prefix("ex", "urn:ex:")).await,
        Err(WriteError::Order)
    ));
    let anonymous = OntologyEvent::Ontology(OntologyId::anonymous());
    writer.write_event(&anonymous).await.unwrap();
    assert!(matches!(
        writer.write_event(&anonymous).await,
        Err(WriteError::Order)
    ));
    assert!(matches!(
        writer.write_event(&prefix("bad.", "urn:ex:")).await,
        Err(WriteError::PrefixDeclaration)
    ));
    // Raw ampersands fit, but the required XML escapes do not.
    let over_budget = format!("urn:{}:", "&".repeat(20));
    assert!(matches!(
        writer.write_event(&prefix("ex", &over_budget)).await,
        Err(WriteError::EventLimit { limit: 65 })
    ));
    writer.write_event(&prefix("ex", "urn:ex:")).await.unwrap();
    assert!(matches!(
        writer.write_event(&prefix("ex", "urn:other:")).await,
        Err(WriteError::PrefixDeclaration)
    ));
    assert!(matches!(
        writer.write_event(&prefix("other", "urn:other:")).await,
        Err(WriteError::PrefixLimit { limit: 1 })
    ));
    writer
        .write_event(&OntologyEvent::Import(iri("urn:import")))
        .await
        .unwrap();
    assert!(matches!(
        writer.write_event(&prefix("late", "urn:late:")).await,
        Err(WriteError::Order)
    ));
    writer.finish().await.unwrap();
    assert!(matches!(writer.finish().await, Err(WriteError::Order)));
    assert_eq!(
        writer.into_inner(),
        b"<Ontology xmlns=\"http://www.w3.org/2002/07/owl#\">\n<Prefix name=\"ex\" IRI=\"urn:ex:\"/>\n<Import>urn:import</Import>\n</Ontology>\n"
    );
}

#[tokio::test]
async fn refuses_mixed_individual_scopes_without_advancing_document_order() {
    let mut writer = OwlXmlWriter::new(Vec::new(), limits(256, 0));
    writer
        .write_event(&OntologyEvent::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    let complex = Axiom::sub_class_of(
        ClassExpression::named(iri("urn:C")),
        ClassExpression::object_one_of(
            ["urn:scope1", "urn:scope2"]
                .map(|scope| {
                    owl_structural_model::Individual::Anonymous(
                        owl_structural_model::BlankNodeId::try_new(iri(scope), "i".to_owned())
                            .unwrap(),
                    )
                })
                .to_vec(),
        )
        .unwrap(),
    );
    assert!(matches!(
        writer
            .write_event(&OntologyEvent::Axiom(Box::new(complex)))
            .await,
        Err(WriteError::Unsupported(
            "multiple anonymous individual scopes in one document"
        ))
    ));
    writer
        .write_event(&OntologyEvent::Import(iri("urn:import")))
        .await
        .unwrap();
    writer.finish().await.unwrap();
    assert_eq!(
        writer.into_inner(),
        b"<Ontology xmlns=\"http://www.w3.org/2002/07/owl#\">\n<Import>urn:import</Import>\n</Ontology>\n"
    );
}

#[tokio::test]
async fn refuses_iris_that_would_change_during_xml_base_resolution() {
    let mut writer = OwlXmlWriter::new(Vec::new(), limits(256, 0));
    let changed = OntologyEvent::Ontology(OntologyId::named(iri("https://example.org/a/../b")));
    assert!(matches!(
        writer.write_event(&changed).await,
        Err(WriteError::IriResolution)
    ));
    writer
        .write_event(&OntologyEvent::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    writer.finish().await.unwrap();
    assert_eq!(
        writer.into_inner(),
        b"<Ontology xmlns=\"http://www.w3.org/2002/07/owl#\">\n</Ontology>\n"
    );
}

#[tokio::test]
async fn backpressures_and_latches_cancelled_or_failed_writes() {
    let (sink, mut read_end) = duplex(4);
    let mut writer = OwlXmlWriter::new(sink, limits(256, 0));
    let event = OntologyEvent::Ontology(OntologyId::anonymous());
    {
        let mut writing = std::pin::pin!(writer.write_event(&event));
        std::future::poll_fn(|cx| {
            assert!(writing.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        let mut output = [0; 4];
        read_end.read_exact(&mut output).await.unwrap();
        assert_eq!(&output, b"<Ont");
    }
    assert!(matches!(writer.finish().await, Err(WriteError::Stopped)));

    let (sink, read_end) = duplex(4);
    drop(read_end);
    let mut writer = OwlXmlWriter::new(sink, limits(256, 0));
    assert!(matches!(
        writer.write_event(&event).await,
        Err(WriteError::Io(_))
    ));
    assert!(matches!(
        writer.write_event(&event).await,
        Err(WriteError::Stopped)
    ));
}

#[tokio::test]
async fn finish_flushes_and_stops_after_flush_failure() {
    #[derive(Default)]
    struct FlushFails(Vec<u8>);

    impl AsyncWrite for FlushFails {
        fn poll_write(
            mut self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            bytes: &[u8],
        ) -> Poll<io::Result<usize>> {
            self.0.extend_from_slice(bytes);
            Poll::Ready(Ok(bytes.len()))
        }

        fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Err(io::Error::other("flush failed")))
        }

        fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    let mut writer = OwlXmlWriter::new(FlushFails::default(), limits(256, 0));
    writer
        .write_event(&OntologyEvent::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    assert!(matches!(writer.finish().await, Err(WriteError::Io(_))));
    assert!(matches!(writer.finish().await, Err(WriteError::Stopped)));
    assert_eq!(
        writer.into_inner().0,
        b"<Ontology xmlns=\"http://www.w3.org/2002/07/owl#\">\n</Ontology>\n"
    );
}

#[tokio::test]
async fn resolves_and_round_trips_unicode_prefix_declarations() {
    let source = r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#">
        <Prefix name="é漢" IRI="https://example.org/terms#"/>
        <Prefix name="" IRI="https://example.org/default#"/>
        <Declaration><Class abbreviatedIRI="é漢:0É·漢"/></Declaration>
        <Declaration><Class abbreviatedIRI=":_élément"/></Declaration>
    </Ontology>"#;
    let config = Config::new(iri("https://example.org/"), limit(65_536));
    let mut events = Vec::new();
    read(source.as_bytes(), &config, async |event| {
        events.push(event);
        Ok::<_, Infallible>(())
    })
    .await
    .unwrap();
    assert_eq!(
        events,
        [
            OntologyEvent::Ontology(OntologyId::anonymous()),
            prefix("é漢", "https://example.org/terms#"),
            prefix("", "https://example.org/default#"),
            OntologyEvent::Axiom(Box::new(Axiom::declaration(Entity::class(iri(
                "https://example.org/terms#0É·漢"
            ))))),
            OntologyEvent::Axiom(Box::new(Axiom::declaration(Entity::class(iri(
                "https://example.org/default#_élément"
            ))))),
        ]
    );
    let mut writer = OwlXmlWriter::new(Vec::new(), limits(8192, 8));
    for event in &events {
        writer.write_event(event).await.unwrap();
    }
    writer.finish().await.unwrap();
    let text = writer.into_inner();
    let mut round_trip = Vec::new();
    read(text.as_slice(), &config, async |event| {
        round_trip.push(event);
        Ok::<_, Infallible>(())
    })
    .await
    .unwrap();
    assert_eq!(round_trip, events);
}
