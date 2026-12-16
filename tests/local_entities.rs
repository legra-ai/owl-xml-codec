mod common;

use common::{read_all, read_until_error};
use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use owl_structural_model::{Annotation, AnnotationValue, OwlLiteral};
use owl_xml_codec::{Config, Error, OntologyEvent};

fn iri(raw: &str) -> Iri<String> {
    Iri::parse_owned(raw.to_owned()).unwrap()
}

fn config() -> Config {
    Config::new(
        iri("https://example.invalid/"),
        NonZeroUsize::new(4096).unwrap(),
    )
}

#[tokio::test]
async fn local_entities_resolve_in_attributes_and_text() {
    let source = br#"<!DOCTYPE o:Ontology [<!ENTITY prop "urn:prop"><!ENTITY text 'some
text'>]>
<o:Ontology xmlns:o="http://www.w3.org/2002/07/owl#">
<o:Annotation><o:AnnotationProperty IRI="&prop;"/><o:Literal>&text;</o:Literal></o:Annotation>
</o:Ontology>"#;
    let events = read_all(source.as_slice(), &config()).await.unwrap();
    assert_eq!(
        events[1],
        OntologyEvent::OntologyAnnotation(Box::new(Annotation::new(
            iri("urn:prop"),
            AnnotationValue::Literal(OwlLiteral::string("some\ntext")),
        )))
    );
}

#[tokio::test]
async fn refuses_nonlocal_nested_or_out_of_order_declarations() {
    const ROOT: &str = r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"/>"#;
    for prolog in [
        r#"<!DOCTYPE Ontology SYSTEM "https://example.invalid/owl.dtd">"#,
        r#"<!DOCTYPE Ontology [<!ENTITY p SYSTEM "https://example.invalid/value">]>"#,
        r#"<!DOCTYPE Ontology [<!ENTITY % p "value">%p;]>"#,
        r#"<!DOCTYPE Ontology [<!ENTITY p "&p;&p;">]>"#,
        r#"<!DOCTYPE Ontology [<!ENTITY p "<Import>urn:x</Import>">]>"#,
        r#"<!DOCTYPE Ontology [<!ATTLIST Ontology ontologyIRI CDATA "urn:x">]>"#,
    ] {
        let xml = format!("{prolog}{ROOT}");
        let (events, result) = read_until_error(xml.as_bytes(), &config()).await;
        assert!(matches!(result, Err(Error::Unsupported(_))), "{prolog}");
        assert!(events.is_empty());
    }
    for xml in [
        format!("<!DOCTYPE Wrong>{ROOT}"),
        format!("<!doctype Ontology>{ROOT}"),
        format!("<!DOCTYPEOntology>{ROOT}"),
        format!("<!DOCTYPE Ontology><!DOCTYPE Ontology>{ROOT}"),
        format!("{ROOT}<!DOCTYPE Ontology>"),
    ] {
        assert!(
            matches!(
                read_all(xml.as_bytes(), &config()).await,
                Err(Error::Syntax(_) | Error::Xml(_))
            ),
            "{xml}"
        );
    }
}

#[tokio::test]
async fn expanded_attribute_bytes_are_bounded_before_element_emission() {
    let iri = "x".repeat(55);
    let xml = format!(
        r#"<!DOCTYPE Ontology [<!ENTITY name "urn:{iri}">]>
<Ontology xmlns="http://www.w3.org/2002/07/owl#" ontologyIRI="&name;&name;&name;"/>"#
    );
    let config = config().with_state_limits(
        NonZeroUsize::new(128).unwrap(),
        NonZeroUsize::new(4).unwrap(),
    );
    let (events, result) = read_until_error(xml.as_bytes(), &config).await;
    assert!(matches!(result, Err(Error::EventLimit { limit: 128 })));
    assert!(events.is_empty());
}
