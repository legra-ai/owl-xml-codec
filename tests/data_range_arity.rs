//! OWL 2 §7 / §8.4 data-range arity (owl-structural-model 2.3.34): a
//! `<Datatype>` in an n-property data restriction is an n-ary datatype, and a
//! range that cannot take the property count is a syntax error.

mod common;
use std::num::NonZeroUsize;

use common::read_all;
use iri_rfc3987::Iri;
use owl_structural_model::{Axiom, ClassExpression, DataArity, DataRange, OntologyId};
use owl_xml_codec::{Config, Error, OntologyEvent, OwlXmlWriter, WriteLimits};

fn iri(s: &str) -> Iri<String> {
    Iri::parse_owned(s.to_owned()).unwrap()
}
fn nary(value: &str, arity: usize) -> DataRange {
    DataRange::nary_datatype(iri(value), DataArity::try_new(arity).unwrap()).unwrap()
}
async fn decoded(xml: &[u8]) -> Result<Vec<OntologyEvent>, Error> {
    read_all(
        xml,
        &Config::new(iri("urn:base"), NonZeroUsize::new(65536).unwrap()),
    )
    .await
}
fn document(body: &str) -> String {
    format!(
        r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><SubClassOf><Class IRI="urn:C"/>{body}</SubClassOf></Ontology>"#
    )
}

#[tokio::test]
async fn multi_property_restrictions_read_their_datatypes_as_nary_and_round_trip() {
    let xml = document(
        r#"<DataAllValuesFrom><DataProperty IRI="urn:p"/><DataProperty IRI="urn:q"/><DataUnionOf><Datatype IRI="urn:d"/><DataComplementOf><Datatype IRI="urn:e"/></DataComplementOf></DataUnionOf></DataAllValuesFrom>"#,
    );
    let expected = OntologyEvent::Axiom(Box::new(Axiom::sub_class_of(
        ClassExpression::named(iri("urn:C")),
        ClassExpression::data_all_values_from(
            vec![iri("urn:p"), iri("urn:q")],
            DataRange::data_union_of(vec![
                nary("urn:d", 2),
                DataRange::data_complement_of(nary("urn:e", 2)),
            ])
            .unwrap(),
        )
        .unwrap(),
    )));
    assert_eq!(decoded(xml.as_bytes()).await.unwrap()[1], expected);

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
    assert_eq!(decoded(&writer.into_inner()).await.unwrap()[1], expected);
}

#[tokio::test]
async fn unary_only_ranges_in_multi_property_restrictions_are_syntax_errors() {
    for body in [
        r#"<DataSomeValuesFrom><DataProperty IRI="urn:p"/><DataProperty IRI="urn:q"/><DataOneOf><Literal>a</Literal></DataOneOf></DataSomeValuesFrom>"#,
        r#"<DataSomeValuesFrom><DataProperty IRI="urn:p"/><DataProperty IRI="urn:q"/><DataIntersectionOf><Datatype IRI="urn:d"/><DataOneOf><Literal>a</Literal></DataOneOf></DataIntersectionOf></DataSomeValuesFrom>"#,
    ] {
        assert!(
            matches!(
                decoded(document(body).as_bytes()).await,
                Err(Error::Element(_))
            ),
            "{body}"
        );
    }
}
