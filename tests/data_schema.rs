use iri_rfc3987::Iri;
use owl_structural_model::{
    Annotation, AnnotationValue, Axiom, AxiomAnnotations, ClassExpression, DataRange,
    FacetRestriction, OntologyId, OwlLiteral,
};
use owl_xml_codec::{Config, Error, OntologyEvent, OwlXmlWriter, WriteLimits, read};
use std::{convert::Infallible, num::NonZeroUsize};

fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}

fn limit(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}

#[tokio::test]
async fn data_property_schema_axioms_round_trip() {
    let property = iri("urn:p");
    let expected = [
        Axiom::data_property_domain(property.clone(), ClassExpression::named(iri("urn:class"))),
        Axiom::data_property_range(
            property.clone(),
            DataRange::Datatype(iri("http://www.w3.org/2001/XMLSchema#string")),
        ),
        Axiom::datatype_definition(
            iri("urn:defined"),
            DataRange::data_union_of(vec![
                DataRange::datatype(iri("urn:first")),
                DataRange::data_intersection_of(vec![
                    DataRange::datatype(iri("urn:second")),
                    DataRange::data_complement_of(DataRange::datatype(iri("urn:third"))),
                ])
                .unwrap(),
            ])
            .unwrap(),
        ),
        Axiom::data_property_range(
            property.clone(),
            DataRange::data_complement_of(DataRange::datatype(iri("urn:defined"))),
        ),
        Axiom::data_property_range(
            property.clone(),
            DataRange::data_complement_of(
                DataRange::data_one_of(vec![
                    OwlLiteral::string("\r\n<&"),
                    OwlLiteral::typed("01", iri("http://www.w3.org/2001/XMLSchema#integer"))
                        .unwrap(),
                    OwlLiteral::language_tagged(
                        "bonjour",
                        rdf_structural_model::LanguageTag::try_new("fr".to_owned()).unwrap(),
                    ),
                    OwlLiteral::string("\r\n<&"),
                ])
                .unwrap(),
            ),
        ),
        Axiom::datatype_definition(
            iri("urn:positive"),
            DataRange::data_complement_of(
                DataRange::datatype_restriction(
                    iri("http://www.w3.org/2001/XMLSchema#integer"),
                    vec![
                        FacetRestriction::new(
                            iri("http://www.w3.org/2001/XMLSchema#minInclusive"),
                            OwlLiteral::typed(
                                "01",
                                iri("http://www.w3.org/2001/XMLSchema#integer"),
                            )
                            .unwrap(),
                        ),
                        FacetRestriction::new(
                            iri("http://www.w3.org/2001/XMLSchema#maxExclusive"),
                            OwlLiteral::typed(
                                "09",
                                iri("http://www.w3.org/2001/XMLSchema#integer"),
                            )
                            .unwrap(),
                        ),
                    ],
                )
                .unwrap(),
            ),
        ),
        Axiom::functional_data_property(property.clone()),
        Axiom::sub_data_property_of(property.clone(), iri("urn:q")),
        Axiom::equivalent_data_properties(vec![property.clone(), iri("urn:q"), property.clone()])
            .unwrap(),
        Axiom::disjoint_data_properties(vec![iri("urn:q"), property]).unwrap(),
    ]
    .map(|axiom| {
        OntologyEvent::Axiom(Box::new(axiom.with_annotations(AxiomAnnotations::new(
            vec![Annotation::new(
                iri("urn:annotation"),
                AnnotationValue::Iri(iri("urn:source")),
            )],
        ))))
    });
    let mut writer = OwlXmlWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: limit(1024),
            prefixes: 0,
        },
    );
    writer
        .write_event(&OntologyEvent::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    for event in &expected {
        writer.write_event(event).await.unwrap();
    }
    writer.finish().await.unwrap();
    let xml = writer.into_inner();
    let mut events = Vec::new();
    read(
        xml.as_slice(),
        &Config::new(iri("urn:base"), limit(4096)),
        async |event| {
            events.push(event);
            Ok::<_, Infallible>(())
        },
    )
    .await
    .unwrap();
    assert_eq!(events[1..], expected);
}

#[tokio::test]
async fn refuses_malformed_schema_axiom_operands() {
    for axiom in [
        r#"<DataPropertyRange><DataProperty IRI="urn:p"/><DatatypeRestriction><Datatype IRI="urn:d"/></DatatypeRestriction></DataPropertyRange>"#,
        r#"<DataPropertyRange><DataProperty IRI="urn:p"/><DatatypeRestriction><FacetRestriction facet="urn:f"><Literal>x</Literal></FacetRestriction><Datatype IRI="urn:d"/></DatatypeRestriction></DataPropertyRange>"#,
        r#"<DataPropertyRange><DataProperty IRI="urn:p"/><DatatypeRestriction><Datatype IRI="urn:d"/><FacetRestriction><Literal>x</Literal></FacetRestriction></DatatypeRestriction></DataPropertyRange>"#,
        r#"<DataPropertyRange><DataProperty IRI="urn:p"/><DatatypeRestriction><Datatype IRI="urn:d"/><FacetRestriction facet="urn:f"/></DatatypeRestriction></DataPropertyRange>"#,
        r#"<DataPropertyRange><DataProperty IRI="urn:p"/><DatatypeRestriction><Datatype IRI="urn:d"/><FacetRestriction facet="urn:f"><Literal>x</Literal><Literal>y</Literal></FacetRestriction></DatatypeRestriction></DataPropertyRange>"#,
        r#"<DataPropertyRange><DataProperty IRI="urn:p"/><DataOneOf/></DataPropertyRange>"#,
        r#"<DataPropertyRange><DataProperty IRI="urn:p"/><DataOneOf><Datatype IRI="urn:d"/></DataOneOf></DataPropertyRange>"#,
        r#"<DataPropertyRange><DataProperty IRI="urn:p"/><DataOneOf><Literal datatypeIRI="urn:d" xml:lang="fr">x</Literal></DataOneOf></DataPropertyRange>"#,
        r#"<DatatypeDefinition><DataProperty IRI="urn:p"/><Datatype IRI="urn:d"/></DatatypeDefinition>"#,
        r#"<DataPropertyRange><DataProperty IRI="urn:p"/><DataUnionOf><Datatype IRI="urn:d"/></DataUnionOf></DataPropertyRange>"#,
        r#"<DataPropertyRange><DataProperty IRI="urn:p"/><DataComplementOf><Datatype IRI="urn:d"/><Datatype IRI="urn:e"/></DataComplementOf></DataPropertyRange>"#,
        r#"<SubDataPropertyOf><DataProperty IRI="urn:p"/><DataProperty IRI="urn:q"/><DataProperty IRI="urn:r"/></SubDataPropertyOf>"#,
        r#"<EquivalentDataProperties><DataProperty IRI="urn:p"/></EquivalentDataProperties>"#,
        r#"<DisjointDataProperties><ObjectProperty IRI="urn:p"/><DataProperty IRI="urn:q"/></DisjointDataProperties>"#,
        r#"<DataPropertyDomain><Class IRI="urn:c"/><DataProperty IRI="urn:p"/></DataPropertyDomain>"#,
        r#"<DataPropertyRange><DataProperty IRI="urn:p"/><Class IRI="urn:c"/></DataPropertyRange>"#,
        r#"<FunctionalDataProperty><DataProperty IRI="urn:p"/><DataProperty IRI="urn:q"/></FunctionalDataProperty>"#,
    ] {
        let xml = format!(r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#">{axiom}</Ontology>"#);
        assert!(matches!(
            read(
                xml.as_bytes(),
                &Config::new(iri("urn:base"), limit(4096)),
                async |_| Ok::<_, Infallible>(())
            )
            .await,
            Err(Error::Syntax(_))
        ));
    }
}

#[tokio::test]
async fn data_property_list_stops_at_node_budget_before_eof() {
    use tokio::io::AsyncWriteExt;
    let (mut input, source) = tokio::io::duplex(512);
    input.write_all(br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><EquivalentDataProperties><DataProperty IRI="urn:p"/><DataProperty IRI="urn:q"/><DataProperty IRI="urn:r"/>"#).await.unwrap();
    let config =
        Config::new(iri("urn:base"), limit(4096)).with_structure_limits(limit(8), limit(3));
    let result = read(source, &config, async |event| {
        assert!(!matches!(event, OntologyEvent::Axiom(_)));
        Ok::<_, Infallible>(())
    })
    .await;
    assert!(matches!(result, Err(Error::StructureLimit("axiom nodes"))));
}

#[tokio::test]
async fn recursive_ranges_respect_reader_and_writer_depth_limits() {
    let xml = br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><DatatypeDefinition><Datatype IRI="urn:d"/><DataComplementOf><Datatype IRI="urn:e"/></DataComplementOf></DatatypeDefinition></Ontology>"#;
    for depth in [3, 4] {
        let config = Config::new(iri("urn:base"), limit(4096))
            .with_structure_limits(limit(depth), limit(16));
        let result = read(xml.as_slice(), &config, async |_| Ok::<_, Infallible>(())).await;
        if depth == 3 {
            assert!(matches!(
                result,
                Err(Error::StructureLimit("nesting depth"))
            ));
        } else {
            result.unwrap();
        }
    }

    let mut range = DataRange::datatype(iri("urn:d"));
    for _ in 0..64 {
        range = DataRange::data_complement_of(range);
    }
    let axiom = OntologyEvent::Axiom(Box::new(Axiom::datatype_definition(iri("urn:x"), range)));
    let mut writer = OwlXmlWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: limit(8192),
            prefixes: 0,
        },
    );
    writer
        .write_event(&OntologyEvent::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    assert!(matches!(
        writer.write_event(&axiom).await,
        Err(owl_xml_codec::WriteError::Unsupported(
            "nesting depth exceeds 64"
        ))
    ));
    assert!(
        !String::from_utf8(writer.into_inner())
            .unwrap()
            .contains("DatatypeDefinition")
    );
}

#[tokio::test]
async fn data_enumeration_stops_at_node_budget_before_eof() {
    use tokio::io::AsyncWriteExt;
    let (mut input, source) = tokio::io::duplex(512);
    input.write_all(br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><DatatypeDefinition><Datatype IRI="urn:d"/><DataOneOf><Literal>x</Literal><Literal>x</Literal>"#).await.unwrap();
    let config =
        Config::new(iri("urn:base"), limit(4096)).with_structure_limits(limit(8), limit(4));
    let result = read(source, &config, async |event| {
        assert!(!matches!(event, OntologyEvent::Axiom(_)));
        Ok::<_, Infallible>(())
    })
    .await;
    assert!(matches!(result, Err(Error::StructureLimit("axiom nodes"))));
}

#[tokio::test]
async fn facet_iri_uses_its_scoped_base() {
    let xml = br##"<Ontology xmlns="http://www.w3.org/2002/07/owl#" xml:base="https://example.org/ontology"><Prefix name="xsd" IRI="http://www.w3.org/2001/XMLSchema#"/><DatatypeDefinition><Datatype IRI="urn:d"/><DatatypeRestriction><Datatype abbreviatedIRI="xsd:integer"/><FacetRestriction xml:base="http://www.w3.org/2001/XMLSchema" facet="#minInclusive"><Literal datatypeIRI="http://www.w3.org/2001/XMLSchema#integer">01</Literal></FacetRestriction></DatatypeRestriction></DatatypeDefinition></Ontology>"##;
    let integer = iri("http://www.w3.org/2001/XMLSchema#integer");
    let mut actual = None;
    read(
        xml.as_slice(),
        &Config::new(iri("urn:base"), limit(4096)),
        async |event| {
            if let OntologyEvent::Axiom(axiom) = event {
                actual = Some(*axiom);
            }
            Ok::<_, Infallible>(())
        },
    )
    .await
    .unwrap();
    let expected = Axiom::datatype_definition(
        iri("urn:d"),
        DataRange::datatype_restriction(
            integer.clone(),
            vec![FacetRestriction::new(
                iri("http://www.w3.org/2001/XMLSchema#minInclusive"),
                OwlLiteral::typed("01", integer).unwrap(),
            )],
        )
        .unwrap(),
    );
    assert_eq!(actual, Some(expected));
}

#[tokio::test]
async fn facet_literal_stops_at_node_budget_before_eof() {
    use tokio::io::AsyncWriteExt;
    let (mut input, source) = tokio::io::duplex(512);
    input.write_all(br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><DatatypeDefinition><Datatype IRI="urn:d"/><DatatypeRestriction><Datatype IRI="urn:type"/><FacetRestriction facet="urn:facet"><Literal>x</Literal>"#).await.unwrap();
    let config =
        Config::new(iri("urn:base"), limit(4096)).with_structure_limits(limit(8), limit(5));
    let result = read(source, &config, async |event| {
        assert!(!matches!(event, OntologyEvent::Axiom(_)));
        Ok::<_, Infallible>(())
    })
    .await;
    assert!(matches!(result, Err(Error::StructureLimit("axiom nodes"))));
}
