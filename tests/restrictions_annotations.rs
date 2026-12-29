mod common;

use common::{read_all, read_available};
use iri_rfc3987::Iri;
use owl_structural_model::{
    Annotation, AnnotationValue, Axiom, AxiomAnnotations, ClassExpression,
    ObjectPropertyExpression, OntologyId, OwlLiteral,
};
use owl_xml_codec::{Config, OntologyEvent, OwlXmlWriter, WriteLimits};
use std::num::NonZeroUsize;
fn iri(s: &str) -> Iri<String> {
    Iri::parse_owned(s.to_owned()).unwrap()
}
fn expected() -> Axiom {
    let nested = Annotation::new(iri("urn:source"), AnnotationValue::Iri(iri("urn:document")));
    Axiom::sub_class_of(
        ClassExpression::named(iri("urn:A")),
        ClassExpression::object_some_values_from(
            ObjectPropertyExpression::inverse_of(iri("urn:p")),
            ClassExpression::object_all_values_from(
                ObjectPropertyExpression::named(iri("urn:q")),
                ClassExpression::named(iri("urn:B")),
            ),
        ),
    )
    .with_annotations(AxiomAnnotations::new(vec![
        Annotation::new(
            iri("urn:label"),
            AnnotationValue::Literal(OwlLiteral::string("a<&\n")),
        )
        .with_annotations(AxiomAnnotations::new(vec![nested])),
    ]))
}
async fn decoded(xml: &[u8]) -> Result<Vec<OntologyEvent>, owl_xml_codec::Error> {
    read_all(
        xml,
        &Config::new(iri("urn:base"), NonZeroUsize::new(65536).unwrap()),
    )
    .await
}
#[tokio::test]
async fn reader_preserves_restrictions_and_nested_annotations() {
    let xml=br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><SubClassOf><Annotation><Annotation><AnnotationProperty IRI="urn:source"/><IRI>urn:document</IRI></Annotation><AnnotationProperty IRI="urn:label"/><Literal>a&lt;&amp;&#10;</Literal></Annotation><Class IRI="urn:A"/><ObjectSomeValuesFrom><ObjectInverseOf><ObjectProperty IRI="urn:p"/></ObjectInverseOf><ObjectAllValuesFrom><ObjectProperty IRI="urn:q"/><Class IRI="urn:B"/></ObjectAllValuesFrom></ObjectSomeValuesFrom></SubClassOf></Ontology>"#;
    assert_eq!(
        decoded(xml).await.unwrap()[1],
        OntologyEvent::Axiom(Box::new(expected()))
    );
}
#[tokio::test]
async fn writer_round_trips_restrictions_and_nested_annotations() {
    let mut writer = OwlXmlWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: NonZeroUsize::new(65536).unwrap(),
            prefixes: 8,
        },
    );
    writer
        .write_event(&OntologyEvent::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    writer
        .write_event(&OntologyEvent::Axiom(Box::new(expected())))
        .await
        .unwrap();
    writer.finish().await.unwrap();
    assert_eq!(
        decoded(&writer.into_inner()).await.unwrap()[1],
        OntologyEvent::Axiom(Box::new(expected()))
    );
}
#[tokio::test]
async fn malformed_restrictions_and_annotation_order_fail() {
    for body in [
        "<ObjectSomeValuesFrom><Class IRI=\"urn:A\"/><ObjectProperty IRI=\"urn:p\"/></ObjectSomeValuesFrom>",
        "<ObjectAllValuesFrom><ObjectProperty IRI=\"urn:p\"/></ObjectAllValuesFrom>",
        "<Class IRI=\"urn:A\"/><Annotation><AnnotationProperty IRI=\"urn:p\"/><IRI>urn:v</IRI></Annotation>",
    ] {
        let xml = format!(
            "<Ontology xmlns=\"http://www.w3.org/2002/07/owl#\"><SubClassOf><Class IRI=\"urn:A\"/>{body}</SubClassOf></Ontology>"
        );
        assert!(decoded(xml.as_bytes()).await.is_err());
    }
}

#[tokio::test]
async fn has_value_and_self_restrictions_round_trip() {
    for expression in [
        ClassExpression::object_has_value(
            ObjectPropertyExpression::inverse_of(iri("urn:p")),
            owl_structural_model::Individual::named(iri("urn:i")),
        ),
        ClassExpression::object_has_self(ObjectPropertyExpression::named(iri("urn:p"))),
    ] {
        let axiom = Axiom::sub_class_of(ClassExpression::thing(), expression);
        let mut w = OwlXmlWriter::new(
            Vec::new(),
            WriteLimits {
                event_bytes: NonZeroUsize::new(4096).unwrap(),
                prefixes: 0,
            },
        );
        w.write_event(&OntologyEvent::Ontology(OntologyId::anonymous()))
            .await
            .unwrap();
        w.write_event(&OntologyEvent::Axiom(Box::new(axiom.clone())))
            .await
            .unwrap();
        w.finish().await.unwrap();
        assert_eq!(
            decoded(&w.into_inner()).await.unwrap()[1],
            OntologyEvent::Axiom(Box::new(axiom))
        );
    }
}

#[tokio::test]
async fn nested_boolean_class_expressions_round_trip() {
    let axiom = Axiom::sub_class_of(
        ClassExpression::named(iri("urn:A")),
        ClassExpression::object_intersection_of(vec![
            ClassExpression::object_some_values_from(
                ObjectPropertyExpression::named(iri("urn:p")),
                ClassExpression::object_union_of(vec![
                    ClassExpression::named(iri("urn:B")),
                    ClassExpression::named(iri("urn:B")),
                ])
                .unwrap(),
            ),
            ClassExpression::object_complement_of(ClassExpression::named(iri("urn:C"))),
        ])
        .unwrap(),
    );
    let event = OntologyEvent::Axiom(Box::new(axiom));
    let mut writer = OwlXmlWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: NonZeroUsize::new(4096).unwrap(),
            prefixes: 0,
        },
    );
    writer
        .write_event(&OntologyEvent::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    writer.write_event(&event).await.unwrap();
    writer.finish().await.unwrap();
    assert_eq!(decoded(&writer.into_inner()).await.unwrap()[1], event);
}

#[tokio::test]
async fn boolean_class_expressions_require_exact_constructor_arity() {
    for body in [
        r#"<ObjectIntersectionOf><Class IRI="urn:B"/></ObjectIntersectionOf>"#,
        "<ObjectUnionOf/>",
        r#"<ObjectComplementOf><Class IRI="urn:B"/><Class IRI="urn:C"/></ObjectComplementOf>"#,
    ] {
        let xml = format!(
            r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><SubClassOf><Class IRI="urn:A"/>{body}</SubClassOf></Ontology>"#
        );
        assert!(matches!(
            decoded(xml.as_bytes()).await,
            Err(owl_xml_codec::Error::Element(_))
        ));
    }
}

#[tokio::test]
async fn boolean_class_list_stops_at_node_budget_before_eof() {
    use tokio::io::AsyncWriteExt;
    let (mut input, source) = tokio::io::duplex(512);
    input.write_all(br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><SubClassOf><Class IRI="urn:A"/><ObjectUnionOf><Class IRI="urn:B"/><Class IRI="urn:C"/>"#).await.unwrap();
    let config = Config::new(iri("urn:base"), NonZeroUsize::new(4096).unwrap())
        .with_structure_limits(NonZeroUsize::new(8).unwrap(), NonZeroUsize::new(4).unwrap());
    let (events, result) = read_available(source, &config).await;
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, OntologyEvent::Axiom(_)))
    );
    assert!(matches!(
        result,
        Err(owl_xml_codec::Error::AxiomNodeLimit { .. })
    ));
}

#[tokio::test]
async fn object_cardinalities_preserve_values_and_default_filler() {
    use owl_structural_model::Cardinality;
    let xml = br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><SubClassOf><ObjectMinCardinality cardinality=" +000184467440737095516160 "><ObjectInverseOf><ObjectProperty IRI="urn:p"/></ObjectInverseOf></ObjectMinCardinality><ObjectMaxCardinality cardinality="-00"><ObjectProperty IRI="urn:q"/><ObjectExactCardinality cardinality="2"><ObjectProperty IRI="urn:r"/><Class IRI="urn:C"/></ObjectExactCardinality></ObjectMaxCardinality></SubClassOf></Ontology>"#;
    let expected = OntologyEvent::Axiom(Box::new(Axiom::sub_class_of(
        ClassExpression::object_min_cardinality(
            Cardinality::try_new("184467440737095516160").unwrap(),
            ObjectPropertyExpression::inverse_of(iri("urn:p")),
            None,
        ),
        ClassExpression::object_max_cardinality(
            Cardinality::from(0),
            ObjectPropertyExpression::named(iri("urn:q")),
            Some(ClassExpression::object_exact_cardinality(
                Cardinality::from(2),
                ObjectPropertyExpression::named(iri("urn:r")),
                Some(ClassExpression::named(iri("urn:C"))),
            )),
        ),
    )));
    assert_eq!(decoded(xml).await.unwrap()[1], expected);
    let mut writer = OwlXmlWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: NonZeroUsize::new(4096).unwrap(),
            prefixes: 0,
        },
    );
    writer
        .write_event(&OntologyEvent::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    writer.write_event(&expected).await.unwrap();
    writer.finish().await.unwrap();
    let output = writer.into_inner();
    assert!(
        str::from_utf8(&output)
            .unwrap()
            .contains("cardinality=\"184467440737095516160\"")
    );
    assert_eq!(decoded(&output).await.unwrap()[1], expected);
}

/// "If CE is missing, it is taken to be owl:Thing" (OWL 2, 8.3), and "if DR is
/// not present, it is taken to be rdfs:Literal" (8.5). The model does not tell
/// which form a document had, and the OWL API writes the short one.
#[tokio::test]
async fn a_cardinality_of_everything_is_written_without_its_last_operand() {
    let written = async |kind: &str, bound: &str, last: &str| {
        let xml = format!(
            "<Ontology xmlns=\"http://www.w3.org/2002/07/owl#\"><SubClassOf>\
             <Class IRI=\"urn:A\"/><{kind}{bound} cardinality=\"1\"><{kind}Property \
             IRI=\"urn:p\"/>{last}</{kind}{bound}></SubClassOf></Ontology>"
        );
        let xml = xml.replace(bound, &format!("{bound}Cardinality"));
        let events = decoded(xml.as_bytes()).await.unwrap();
        let limits = WriteLimits {
            event_bytes: NonZeroUsize::new(4096).unwrap(),
            prefixes: 0,
        };
        let mut writer = OwlXmlWriter::new(Vec::new(), limits);
        for event in &events {
            writer.write_event(event).await.unwrap();
        }
        writer.finish().await.unwrap();
        let output = writer.into_inner();
        assert_eq!(decoded(&output).await.unwrap(), events);
        (events, String::from_utf8(output).unwrap())
    };
    for (kind, all, other) in [
        (
            "Object",
            "<Class IRI=\"http://www.w3.org/2002/07/owl#Thing\"/>",
            "<Class IRI=\"urn:B\"/>",
        ),
        (
            "Data",
            "<Datatype IRI=\"http://www.w3.org/2000/01/rdf-schema#Literal\"/>",
            "<Datatype IRI=\"urn:D\"/>",
        ),
    ] {
        for bound in ["Min", "Max", "Exact"] {
            let (axiom, short) = written(kind, bound, "").await;
            assert!(short.contains("Property IRI=\"urn:p\"/></"), "{short}");
            let (explicit, output) = written(kind, bound, all).await;
            assert_eq!(explicit, axiom);
            assert_eq!(output, short);
            let (another, qualified) = written(kind, bound, other).await;
            assert_ne!(another, axiom);
            assert!(qualified.contains(other), "{qualified}");
        }
    }
}

#[tokio::test]
async fn rejects_invalid_cardinality_and_operand_order() {
    for restriction in [
        r#"<ObjectMinCardinality><ObjectProperty IRI="urn:p"/></ObjectMinCardinality>"#,
        r#"<ObjectMinCardinality cardinality="-1"><ObjectProperty IRI="urn:p"/></ObjectMinCardinality>"#,
        r#"<ObjectMinCardinality cardinality="1 2"><ObjectProperty IRI="urn:p"/></ObjectMinCardinality>"#,
        r#"<ObjectMinCardinality cardinality="1.0"><ObjectProperty IRI="urn:p"/></ObjectMinCardinality>"#,
        r#"<ObjectMaxCardinality cardinality="2"><Class IRI="urn:C"/><ObjectProperty IRI="urn:p"/></ObjectMaxCardinality>"#,
        r#"<ObjectExactCardinality cardinality="2"><ObjectProperty IRI="urn:p"/><Class IRI="urn:C"/><Class IRI="urn:D"/></ObjectExactCardinality>"#,
    ] {
        let xml = format!(
            r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><SubClassOf><Class IRI="urn:A"/>{restriction}</SubClassOf></Ontology>"#
        );
        assert!(matches!(
            decoded(xml.as_bytes()).await,
            Err(owl_xml_codec::Error::Element(_))
        ));
    }
}

#[tokio::test]
async fn class_assertions_and_data_domains_share_class_expressions() {
    use owl_structural_model::Individual;
    let enumeration = ClassExpression::object_one_of(vec![
        Individual::named(iri("urn:i")),
        Individual::named(iri("urn:j")),
        Individual::named(iri("urn:i")),
    ])
    .unwrap();
    let events = [
        Axiom::class_assertion(enumeration.clone(), Individual::named(iri("urn:k")))
            .with_annotations(AxiomAnnotations::new(vec![Annotation::new(
                iri("urn:annotation"),
                AnnotationValue::Iri(iri("urn:source")),
            )])),
        Axiom::data_property_domain(
            iri("urn:p"),
            ClassExpression::object_complement_of(enumeration),
        ),
    ]
    .map(|axiom| OntologyEvent::Axiom(Box::new(axiom)));
    let mut writer = OwlXmlWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: NonZeroUsize::new(4096).unwrap(),
            prefixes: 0,
        },
    );
    writer
        .write_event(&OntologyEvent::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    for event in &events {
        writer.write_event(event).await.unwrap();
    }
    writer.finish().await.unwrap();
    assert_eq!(&decoded(&writer.into_inner()).await.unwrap()[1..], &events);
}

#[tokio::test]
async fn object_enumeration_rejects_empty_and_preserves_typed_anonymous_refusal() {
    for (body, anonymous) in [
        ("<ObjectOneOf/>", false),
        (
            r#"<ObjectOneOf><AnonymousIndividual nodeID="b"/></ObjectOneOf>"#,
            true,
        ),
        (r#"<ObjectOneOf><Class IRI="urn:c"/></ObjectOneOf>"#, false),
    ] {
        let xml = format!(
            r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><ClassAssertion>{body}<NamedIndividual IRI="urn:i"/></ClassAssertion></Ontology>"#
        );
        let result = decoded(xml.as_bytes()).await;
        if anonymous {
            assert!(matches!(
                result,
                Err(owl_xml_codec::Error::Unsupported(
                    "anonymous individual requires caller scope"
                ))
            ));
        } else {
            assert!(matches!(result, Err(owl_xml_codec::Error::Element(_))));
        }
    }
}

#[tokio::test]
async fn data_value_restrictions_share_literal_and_range_round_trip() {
    use owl_structural_model::DataRange;
    let range = DataRange::data_complement_of(
        DataRange::data_one_of(vec![OwlLiteral::string("<&\r")]).unwrap(),
    );
    let p = iri("urn:p");
    let axiom = Axiom::sub_class_of(
        ClassExpression::data_some_values_from(vec![p.clone()], range).unwrap(),
        ClassExpression::object_intersection_of(vec![
            ClassExpression::data_all_values_from(
                vec![p.clone()],
                DataRange::datatype(iri("http://www.w3.org/2001/XMLSchema#integer")),
            )
            .unwrap(),
            ClassExpression::data_has_value(
                p,
                OwlLiteral::typed("01", iri("http://www.w3.org/2001/XMLSchema#integer")).unwrap(),
            ),
        ])
        .unwrap(),
    );
    let event = OntologyEvent::Axiom(Box::new(axiom));
    let mut writer = OwlXmlWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: NonZeroUsize::new(4096).unwrap(),
            prefixes: 0,
        },
    );
    writer
        .write_event(&OntologyEvent::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    writer.write_event(&event).await.unwrap();
    writer.finish().await.unwrap();
    assert_eq!(decoded(&writer.into_inner()).await.unwrap()[1], event);
}

#[tokio::test]
async fn data_value_restrictions_reject_missing_misordered_and_excess_operands() {
    for body in [
        r#"<DataSomeValuesFrom><Datatype IRI="urn:d"/><DataProperty IRI="urn:p"/></DataSomeValuesFrom>"#,
        r#"<DataAllValuesFrom><DataProperty IRI="urn:p"/></DataAllValuesFrom>"#,
        r#"<DataAllValuesFrom><DataProperty IRI="urn:p"/><Datatype IRI="urn:d"/><DataProperty IRI="urn:q"/></DataAllValuesFrom>"#,
        r#"<DataHasValue><DataProperty IRI="urn:p"/><DataProperty IRI="urn:q"/><Literal>x</Literal></DataHasValue>"#,
        r#"<DataHasValue><DataProperty IRI="urn:p"/><Literal>x</Literal><Literal>y</Literal></DataHasValue>"#,
    ] {
        let xml = format!(
            r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><SubClassOf><Class IRI="urn:A"/>{body}</SubClassOf></Ontology>"#
        );
        assert!(matches!(
            decoded(xml.as_bytes()).await,
            Err(owl_xml_codec::Error::Element(_))
        ));
    }
}

#[tokio::test]
async fn data_cardinalities_round_trip_defaults_and_nested_ranges() {
    use owl_structural_model::{Cardinality, DataRange, UnaryDataRange};
    let input = br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><SubClassOf><DataMinCardinality cardinality=" +000184467440737095516160 "><DataProperty IRI="urn:p"/></DataMinCardinality><ObjectIntersectionOf><DataMaxCardinality cardinality="-0"><DataProperty IRI="urn:q"/><DataOneOf><Literal datatypeIRI="http://www.w3.org/2001/XMLSchema#integer">01</Literal></DataOneOf></DataMaxCardinality><DataExactCardinality cardinality="2"><DataProperty IRI="urn:r"/><DataComplementOf><Datatype IRI="urn:d"/></DataComplementOf></DataExactCardinality></ObjectIntersectionOf></SubClassOf></Ontology>"#;
    let expected = OntologyEvent::Axiom(Box::new(Axiom::sub_class_of(
        ClassExpression::data_min_cardinality(
            Cardinality::try_new("184467440737095516160").unwrap(),
            iri("urn:p"),
            None,
        ),
        ClassExpression::object_intersection_of(vec![
            ClassExpression::data_max_cardinality(
                Cardinality::from(0),
                iri("urn:q"),
                Some(
                    UnaryDataRange::try_new(
                        DataRange::data_one_of(vec![
                            OwlLiteral::typed(
                                "01",
                                iri("http://www.w3.org/2001/XMLSchema#integer"),
                            )
                            .unwrap(),
                        ])
                        .unwrap(),
                    )
                    .unwrap(),
                ),
            ),
            ClassExpression::data_exact_cardinality(
                Cardinality::from(2),
                iri("urn:r"),
                Some(
                    UnaryDataRange::try_new(DataRange::data_complement_of(DataRange::datatype(
                        iri("urn:d"),
                    )))
                    .unwrap(),
                ),
            ),
        ])
        .unwrap(),
    )));
    assert_eq!(decoded(input).await.unwrap()[1], expected);
    let mut writer = OwlXmlWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: NonZeroUsize::new(4096).unwrap(),
            prefixes: 0,
        },
    );
    writer
        .write_event(&OntologyEvent::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    writer.write_event(&expected).await.unwrap();
    writer.finish().await.unwrap();
    let output = writer.into_inner();
    assert_eq!(decoded(&output).await.unwrap()[1], expected);
}

#[tokio::test]
async fn data_cardinalities_reject_missing_properties_and_extra_ranges() {
    for body in [
        r#"<DataMinCardinality cardinality="1"><Datatype IRI="urn:d"/></DataMinCardinality>"#,
        r#"<DataMaxCardinality cardinality="1"><DataProperty IRI="urn:p"/><DataProperty IRI="urn:q"/></DataMaxCardinality>"#,
        r#"<DataExactCardinality cardinality="1"><DataProperty IRI="urn:p"/><Datatype IRI="urn:d"/><Datatype IRI="urn:e"/></DataExactCardinality>"#,
        r#"<DataExactCardinality cardinality="-1"><DataProperty IRI="urn:p"/></DataExactCardinality>"#,
    ] {
        let input = format!(
            r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><SubClassOf><Class IRI="urn:A"/>{body}</SubClassOf></Ontology>"#
        );
        assert!(matches!(
            decoded(input.as_bytes()).await,
            Err(owl_xml_codec::Error::Element(_))
        ));
    }
}
