//! What a person reads when a document is wrong.

mod common;

use std::num::NonZeroUsize;

use common::read_all;
use owl_xml_codec::{Config, ElementProblem, Error, Excerpt};

const OWL: &str = "http://www.w3.org/2002/07/owl#";

async fn error(document: &str) -> Error {
    let config = Config::without_base(NonZeroUsize::new(1 << 22).unwrap());
    let result = read_all(document.as_bytes(), &config).await;
    result.expect_err(document)
}

async fn assert_error(document: &str, expected: &str) {
    assert_eq!(error(document).await.to_string(), expected, "{document}");
}

fn ontology(members: &str) -> String {
    format!("<Ontology xmlns=\"{OWL}\" xmlns:owl=\"{OWL}\">{members}</Ontology>")
}

#[tokio::test]
async fn the_first_element_tells_what_the_document_is() {
    let expected = format!("the first element has to be <Ontology xmlns=\"{OWL}\">");
    for (document, message) in [
        (
            "<Ontology ontologyIRI=\"urn:o\"/>",
            format!("<Ontology>: it has no namespace; add xmlns=\"{OWL}\""),
        ),
        (
            "<Ontology xmlns=\"urn:o#\"/>",
            format!("<Ontology>: its namespace is \"urn:o#\"; elements of OWL/XML are in {OWL}"),
        ),
        (
            "<o:Ontology/>",
            "<o:Ontology>: nothing declares its prefix \"o\"".to_owned(),
        ),
        (
            "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"/>",
            "<rdf:RDF>: the document is RDF/XML, not OWL/XML".to_owned(),
        ),
        ("<html/>", format!("<html>: {expected}")),
        (
            "<EquivalentClasses/>",
            format!("<EquivalentClasses>: {expected}"),
        ),
        (
            "<Declaration xmlns=\"http://www.w3.org/2002/07/owl#\"/>",
            format!("<Declaration>: {expected}"),
        ),
        (
            "Prefix: owl: <http://www.w3.org/2002/07/owl#>",
            "the document does not start with an element of XML but with text: \"Prefix: owl:\""
                .to_owned(),
        ),
    ] {
        assert_error(document, &message).await;
    }
}

#[tokio::test]
async fn an_element_in_the_wrong_place_tells_what_is_expected() {
    for (members, message) in [
        (
            "<Declaration><Class IRI=\"urn:a\"/><Class IRI=\"urn:b\"/></Declaration>",
            "<Class>: it is one too many; the element around it takes one entity",
        ),
        (
            "<ClassAssertion><Class IRI=\"urn:a\"/><Class IRI=\"urn:b\"/></ClassAssertion>",
            "<Class>: it cannot stand here; expected an individual",
        ),
        (
            "<ClassAssertion><Class IRI=\"urn:a\"/><NamedIndividual IRI=\"urn:i\"/>\
             <NamedIndividual IRI=\"urn:j\"/></ClassAssertion>",
            "<NamedIndividual>: it is one too many; the element around it takes one class \
             expression and one individual",
        ),
        (
            "<Declaration><Class IRI=\"urn:a\"><Class IRI=\"urn:b\"/></Class></Declaration>",
            "<Class>: it cannot stand here; the element around it has to be empty",
        ),
        (
            "<Prefix name=\"a\" IRI=\"urn:a\"><Class IRI=\"urn:b\"/></Prefix>",
            "<Class>: it cannot stand here; the element around it has to be empty",
        ),
        (
            "<Import>urn:a<Class IRI=\"urn:b\"/></Import>",
            "<Class>: it cannot stand here; only text can",
        ),
        (
            "<AnnotationAssertion><AnnotationProperty IRI=\"urn:p\"/><IRI>urn:a</IRI>\
             <Literal>a <b/></Literal></AnnotationAssertion>",
            "<b>: it cannot stand here; only text can",
        ),
        (
            "<Import>urn:a</Import><Prefix name=\"a\" IRI=\"urn:a\"/>",
            "<Prefix>: it comes too late: first every Prefix, then every Import, then the \
             annotations of the ontology, and then the axioms",
        ),
        (
            "<e:note xmlns:e=\"urn:e\"/>",
            "<e:note>: its namespace is \"urn:e\"; elements of OWL/XML are in \
             http://www.w3.org/2002/07/owl#",
        ),
        (
            "<Declaration><Class IRI=\"urn:a\"/></Declaration> {{ADD-DATA}}",
            "there is text between the elements: \"{{ADD-DATA}}\"",
        ),
        (
            "&#x200B;",
            "there is text between the elements: \"<U+200B>\"",
        ),
        (
            "&axioms;",
            "the entity &axioms;, which stands between the elements, is not supported; write \
             its content there",
        ),
        (
            "&a\u{200D}b;",
            "the entity &a<U+200D>b;, which stands between the elements, is not supported; \
             write its content there",
        ),
    ] {
        assert_error(&ontology(members), message).await;
    }
}

#[tokio::test]
async fn missing_parts_are_counted() {
    let class = "<Class IRI=\"urn:a\"/>";
    let property = "<ObjectProperty IRI=\"urn:p\"/>";
    let individual = "<NamedIndividual IRI=\"urn:i\"/>";
    for (members, message) in [
        (
            format!("<EquivalentClasses>{class}</EquivalentClasses>"),
            "<EquivalentClasses>: it needs at least 2 class expressions, and has 1",
        ),
        (
            format!(
                "<owl:SubClassOf>{class}<ObjectUnionOf>{class}</ObjectUnionOf></owl:SubClassOf>"
            ),
            "<ObjectUnionOf>: it needs at least 2 class expressions, and has 1",
        ),
        (
            format!("<owl:SubClassOf>{class}</owl:SubClassOf>"),
            "<owl:SubClassOf>: it is not complete; it needs two class expressions",
        ),
        (
            "<DifferentIndividuals/>".to_owned(),
            "<DifferentIndividuals>: it needs at least 2 individuals, and has 0",
        ),
        (
            format!("<SameIndividual>{individual}</SameIndividual>"),
            "<SameIndividual>: it needs at least 2 individuals, and has 1",
        ),
        (
            format!(
                "<SubObjectPropertyOf><ObjectPropertyChain>{property}</ObjectPropertyChain>\
                 {property}</SubObjectPropertyOf>"
            ),
            "<ObjectPropertyChain>: it needs at least 2 object properties, and has 1",
        ),
        (
            "<DisjointDataProperties><DataProperty IRI=\"urn:d\"/></DisjointDataProperties>"
                .to_owned(),
            "<DisjointDataProperties>: it needs at least 2 data properties, and has 1",
        ),
        (
            format!("<DisjointUnion>{class}{class}</DisjointUnion>"),
            "<DisjointUnion>: it needs at least 2 class expressions, and has 1",
        ),
    ] {
        assert_error(&ontology(&members), message).await;
    }
}

#[tokio::test]
async fn a_wrong_value_is_shown() {
    let class = |attributes: &str| format!("<Declaration><Class {attributes}/></Declaration>");
    let literal = |attributes: &str| {
        format!(
            "<AnnotationAssertion><AnnotationProperty IRI=\"urn:p\"/><IRI>urn:a</IRI>\
             <Literal {attributes}>a</Literal></AnnotationAssertion>"
        )
    };
    for (members, message) in [
        (
            class("IRI=\"#Cerebral Palsy\""),
            "<Class>: \"#Cerebral Palsy\" is not an IRI; write a space as %20",
        ),
        (
            class("IRI=\"urn:a#b[c]\""),
            "<Class>: \"urn:a#b[c]\" is not an IRI: '[' cannot stand there",
        ),
        (
            "<Prefix name=\"a\" IRI=\"urn:a##\"/>".to_owned(),
            "<Prefix>: \"urn:a##\" is not an IRI: '#' cannot stand there",
        ),
        (
            "<Import>urn:a\nb</Import>".to_owned(),
            "<Import>: \"urn:a<U+000A>b\" is not an IRI: '<U+000A>' cannot stand there",
        ),
        (
            "<Prefix name=\"xsd:\" IRI=\"urn:a\"/>".to_owned(),
            "the prefix name \"xsd:\" has a colon at its end; write name=\"xsd\"",
        ),
        (
            "<Prefix name=\"_a\" IRI=\"urn:a\"/>".to_owned(),
            "\"_a\" is not a prefix name: it has to start with a letter, and can have letters, \
             digits, '.', '-' and '_', but no '.' at its end",
        ),
        (
            "<Prefix name=\"a\" IRI=\"urn:a\"/><Prefix name=\"a\" IRI=\"urn:a\"/>".to_owned(),
            "the prefix \"a\" is declared twice",
        ),
        (
            class("abbreviatedIRI=\"a:b\""),
            "<Class>: no Prefix element declares the prefix \"a\" of \"a:b\"",
        ),
        (
            class("abbreviatedIRI=\"http://example.org/a\""),
            "<Class>: \"http://example.org/a\" is a full IRI; write it as an IRI",
        ),
        (
            class("abbreviatedIRI=\"teapot\""),
            "<Class>: \"teapot\" is not an abbreviated IRI: it has no prefix with a colon",
        ),
        (
            format!(
                "<Prefix name=\"a\" IRI=\"urn:a\"/>{}",
                class("abbreviatedIRI=\"a:b/c\"")
            ),
            "<Class>: \"a:b/c\" is not an abbreviated IRI: '/' cannot stand there; write the \
             full IRI",
        ),
        (class(""), "<Class>: it needs an IRI or an abbreviatedIRI"),
        (
            class("IRI=\"urn:a\" abbreviatedIRI=\"a:b\""),
            "<Class>: it has an IRI and an abbreviatedIRI, and can have only one of them",
        ),
        (
            class("IRI=\"urn:a\" IRI=\"urn:a\""),
            "<Class>: it has the attribute \"IRI\" twice",
        ),
        (
            "<Prefix IRI=\"urn:a\"/>".to_owned(),
            "<Prefix>: it needs the attribute name",
        ),
        (
            literal("datetypeIRI=\"urn:a\""),
            "<Literal>: OWL/XML has no attribute \"datetypeIRI\" here",
        ),
        (
            literal("xml:lang=\"example.org&gt;\""),
            "<Literal>: the xml:lang \"example.org>\" is not a language tag, such as \"en\" or \
             \"de-CH\"",
        ),
        (
            literal("xml:lang=\"en\" datatypeIRI=\"urn:a\""),
            "<Literal>: it has the xml:lang \"en\" and the datatypeIRI \"urn:a\", and can have \
             only one of them",
        ),
        (
            literal("datatypeIRI=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#langString\""),
            "<Literal>: its datatype is that of text in a language, so it needs an xml:lang",
        ),
        (
            "<Declaration xml:lang=\"de\"><Class IRI=\"urn:a\"/></Declaration>".to_owned(),
            "<Declaration>: the attribute \"xml:lang\" is not supported here",
        ),
        (
            "<SubClassOf><Class IRI=\"urn:a\"/><ObjectMinCardinality cardinality=\"-1\"/>\
             </SubClassOf>"
                .to_owned(),
            "<ObjectMinCardinality>: the cardinality \"-1\" is not a whole number from 0 up",
        ),
    ] {
        assert_error(&ontology(&members), message).await;
    }
}

#[tokio::test]
async fn the_name_of_an_anonymous_individual_is_shown() {
    let config = Config::without_base(NonZeroUsize::new(1 << 20).unwrap())
        .with_blank_node_scope(iri_rfc3987::Iri::parse_owned("urn:scope".to_owned()).unwrap());
    let document = ontology(
        "<ClassAssertion><Class IRI=\"urn:a\"/><AnonymousIndividual nodeID=\"_:a!b\"/>\
         </ClassAssertion>",
    );
    let error = read_all(document.as_bytes(), &config).await.unwrap_err();
    assert_eq!(
        error.to_string(),
        "<AnonymousIndividual>: the nodeID \"a!b\" is not a name: it has to start with a letter \
         or '_', and can have letters, digits, '.', '-' and '_'"
    );
}

/// The error keeps the part with the character that is wrong.
#[tokio::test]
async fn a_long_value_stays_short() {
    let long = "a".repeat(500_000);
    let document = ontology(&format!(
        "<Declaration><Class IRI=\"urn:{long} {long}\"/></Declaration>"
    ));
    let Error::Element(error) = error(&document).await else {
        panic!("not about an element");
    };
    let ElementProblem::Iri { value, character } = &error.problem else {
        panic!("{error}");
    };
    assert_eq!(*character, Some(' '));
    assert!(value.as_str().contains("a a") && value.is_cut());
    assert!(value.as_str().len() <= Excerpt::MAX_BYTES);

    for members in [
        format!("<Declaration><Class abbreviatedIRI=\"{long}:{long}\"/></Declaration>"),
        format!("<Declaration><Class {long}=\"\" IRI=\"urn:a\"/></Declaration>"),
        format!("<Prefix name=\"{long}!\" IRI=\"urn:a\"/>"),
        format!("<Prefix name=\"{long}\" IRI=\"urn:a\"/>").repeat(2),
        format!("<{long}:a/>"),
        long.clone(),
        format!("&{long};"),
    ] {
        let text = self::error(&ontology(&members)).await.to_string();
        assert!(text.len() < 700, "{} bytes", text.len());
    }
}

/// The error keeps the whole IRI, for a program. Its message does not.
#[tokio::test]
async fn the_message_about_a_long_relative_iri_stays_short() {
    let long = "a".repeat(500_000);
    let document = ontology(&format!(
        "<Declaration><Class IRI=\"#{long}z\"/></Declaration>"
    ));
    let error = error(&document).await;
    let expected = format!(
        "relative IRI <#{}…{}z> without a base",
        "a".repeat(99),
        "a".repeat(59)
    );
    assert_eq!(error.to_string(), expected);
    let Error::RelativeIri { reference } = error else {
        panic!("{error}");
    };
    assert_eq!(reference.len(), long.len() + 2);
}
