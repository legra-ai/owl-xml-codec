//! The default limits take the axioms of large ontologies.

mod common;

use std::fmt::Write as _;
use std::num::NonZeroUsize;

use common::read_all;
use iri_rfc3987::Iri;
use owl_structural_model::{
    Annotation, AnnotationValue, Axiom, AxiomAnnotations, ClassExpression, DataRange, Individual,
    OntologyId,
};
use owl_xml_codec::{Config, Error, OntologyEvent, OwlXmlWriter, WriteError, WriteLimits};

fn size(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}

fn iri(text: String) -> Iri<String> {
    Iri::parse_owned(text).unwrap()
}

fn config() -> Config {
    Config::new(iri("urn:base".to_owned()), size(1 << 28))
}

fn individuals(count: usize) -> Vec<Individual> {
    (0..count)
        .map(|index| Individual::named(iri(format!("urn:i:{index}"))))
        .collect()
}

async fn write(axiom: Axiom, depth: Option<usize>) -> Result<Vec<u8>, WriteError> {
    let limits = WriteLimits {
        event_bytes: size(1 << 26),
        prefixes: 0,
    };
    let mut writer = OwlXmlWriter::new(Vec::new(), limits);
    if let Some(depth) = depth {
        writer = writer.with_depth_limit(size(depth));
    }
    writer
        .write_event(&OntologyEvent::Ontology(OntologyId::anonymous()))
        .await?;
    writer
        .write_event(&OntologyEvent::Axiom(Box::new(axiom)))
        .await?;
    writer.finish().await?;
    Ok(writer.into_inner())
}

/// The axiom of a document, written again: comparing two long lists of
/// operands takes time in proportion to the square of their length.
async fn again(document: &[u8], config: &Config) -> Result<Vec<u8>, Error> {
    let mut events = read_all(document, config).await?;
    let Some(OntologyEvent::Axiom(axiom)) = events.pop() else {
        panic!("an axiom is read");
    };
    Ok(write(*axiom, Some(Config::MAX_DEPTH)).await.unwrap())
}

#[tokio::test]
async fn long_lists_are_read() {
    let class = || ClassExpression::named(iri("urn:c".to_owned()));
    for axiom in [
        Axiom::different_individuals(individuals(100_000)).unwrap(),
        Axiom::sub_class_of(
            class(),
            ClassExpression::object_one_of(individuals(5000)).unwrap(),
        ),
        Axiom::disjoint_classes(vec![class(); 5000]).unwrap(),
    ] {
        let text = write(axiom, None).await.unwrap();
        assert!(again(&text, &config()).await.unwrap() == text);
    }
}

#[tokio::test]
async fn a_long_literal_and_many_prefixes_are_read() {
    let mut document = "<Ontology xmlns=\"http://www.w3.org/2002/07/owl#\"".to_owned();
    for index in 0..500 {
        write!(document, " xmlns:p{index}=\"urn:p{index}:\"").unwrap();
    }
    document.push('>');
    for index in 0..500 {
        write!(
            document,
            "<Prefix name=\"p{index}\" IRI=\"urn:p{index}:\"/>"
        )
        .unwrap();
    }
    let literal = "text ".repeat(100_000);
    write!(
        document,
        "<Annotation><AnnotationProperty abbreviatedIRI=\"p499:a\"/>\
         <Literal>{literal}</Literal></Annotation></Ontology>"
    )
    .unwrap();
    let events = read_all(document.as_bytes(), &config()).await.unwrap();
    assert_eq!(events.len(), 502);
}

#[tokio::test]
async fn the_writer_nests_as_deep_as_it_is_told() {
    let nested = |levels| {
        let class = ClassExpression::named(iri("urn:c".to_owned()));
        let expression = (1..levels).fold(class.clone(), |inner, _| {
            ClassExpression::object_complement_of(inner)
        });
        Axiom::sub_class_of(class, expression)
    };
    for (limit, deepest) in [(None, 64), (Some(100), 100), (Some(usize::MAX), 256)] {
        write(nested(deepest), limit).await.unwrap();
        assert!(matches!(
            write(nested(deepest + 1), limit).await,
            Err(WriteError::Unsupported("nesting depth limit"))
        ));
    }
    // Data ranges and annotations nest as deep.
    let datatype = || iri("urn:d".to_owned());
    let range = (1..256).fold(DataRange::datatype(datatype()), |inner, _| {
        DataRange::data_complement_of(inner)
    });
    let annotation = |inner| {
        Annotation::new(datatype(), AnnotationValue::Iri(datatype()))
            .with_annotations(AxiomAnnotations::new(inner))
    };
    let annotations = (1..256).fold(annotation(vec![]), |inner, _| annotation(vec![inner]));
    let axiom = Axiom::datatype_definition(datatype(), range)
        .with_annotations(AxiomAnnotations::new(vec![annotations]));
    write(axiom, Some(256)).await.unwrap();

    let text = write(nested(200), Some(200)).await.unwrap();
    assert!(again(&text, &config()).await.is_err());
    let deep = config().with_structure_limits(size(210), size(1000));
    assert_eq!(again(&text, &deep).await.unwrap(), text);
}
