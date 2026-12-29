//! Documents made to exhaust or confuse the reader end in a typed error.

mod common;

use std::fmt::Write;
use std::num::NonZeroUsize;

use common::pieces::Pieces;
use iri_rfc3987::Iri;
use owl_xml_codec::{
    Config, DocumentPosition, Error, OntologyEvent, OwlXmlReader, PrefixDeclarationError,
};

const OPEN: &str = "<Ontology xmlns=\"http://www.w3.org/2002/07/owl#\">";

fn size(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}

fn config() -> Config {
    Config::new(
        Iri::parse_owned("urn:document".to_owned()).unwrap(),
        size(1 << 26),
    )
    .with_blank_node_scope(Iri::parse_owned("urn:scope".to_owned()).unwrap())
    .with_state_limits(size(1 << 16), size(64))
    .with_axiom_text_limit(size(4 << 20))
}

/// The number of events, the failure and its place.
type Outcome = (usize, Option<(String, Option<DocumentPosition>)>);

async fn outcome(source: Pieces<'_>, config: Config) -> Outcome {
    let mut reader = OwlXmlReader::new(source, config);
    let mut events = 0;
    loop {
        match reader.next_event().await {
            Ok(Some(_)) => events += 1,
            Ok(None) => return (events, None),
            Err(error) => {
                let position = reader.error_position();
                assert!(position.is_some(), "{error}");
                assert!(matches!(reader.next_event().await, Err(Error::Failed)));
                return (events, Some((error.to_string(), position)));
            }
        }
    }
}

async fn error(document: &str, config: Config) -> Error {
    let mut reader = OwlXmlReader::new(document.as_bytes(), config);
    loop {
        match reader.next_event().await {
            Ok(Some(_)) => {}
            Ok(None) => panic!("the document was read"),
            Err(error) => return error,
        }
    }
}

#[tokio::test]
async fn deep_nesting_ends_at_the_depth_limit() {
    let nested = "<ObjectComplementOf>".repeat(100_000);
    let document = format!("{OPEN}<SubClassOf>{nested}");
    assert!(matches!(
        error(&document, config()).await,
        Error::DepthLimit { limit: 64 }
    ));
    // The configured depth cannot be raised to where values overflow the stack.
    let config = config().with_structure_limits(size(usize::MAX), size(usize::MAX));
    assert!(matches!(
        error(&document, config).await,
        Error::DepthLimit { limit: 256 }
    ));
}

/// The deepest accepted value is read, compared, copied and dropped on the
/// small stack of a test thread.
#[tokio::test]
async fn the_deepest_expression_is_usable() {
    let depth = Config::MAX_DEPTH - 3;
    let document = format!(
        "{OPEN}<SubClassOf>{}<Class IRI=\"urn:c\"/>{}<Class IRI=\"urn:d\"/></SubClassOf></Ontology>",
        "<ObjectComplementOf>".repeat(depth),
        "</ObjectComplementOf>".repeat(depth),
    );
    let config = config().with_structure_limits(size(usize::MAX), size(usize::MAX));
    let events = common::read_all(document.as_bytes(), &config)
        .await
        .unwrap();
    let [_, OntologyEvent::Axiom(axiom)] = events.as_slice() else {
        panic!("one axiom was read");
    };
    assert_eq!(&axiom.clone(), axiom);
    assert!(!format!("{axiom:?}").is_empty());
}

#[tokio::test]
async fn huge_tokens_end_at_the_event_limit() {
    let long = "a".repeat(1 << 20);
    for document in [
        format!("<{long}"),
        format!("{OPEN}<Declaration><Class IRI=\"{long}"),
        format!("{OPEN}<!--{long}"),
        format!("{OPEN}<?{long}"),
        format!("{OPEN}<Import>{long}"),
        format!("{OPEN}<Import><![CDATA[{long}"),
        format!("{OPEN}<Import>&{long}"),
        format!("<!DOCTYPE Ontology [<!ENTITY a \"{long}"),
    ] {
        let failure = error(&document, config()).await;
        assert!(
            matches!(failure, Error::EventLimit { limit: 65_536 }),
            "{failure}"
        );
    }
}

#[tokio::test]
async fn text_in_many_events_ends_at_the_text_limit() {
    let document = format!("{OPEN}<Import>{}", "a&amp;".repeat(100_000));
    assert!(matches!(
        error(&document, config()).await,
        Error::TextLimit { limit: 65_536 }
    ));
}

#[tokio::test]
async fn many_declarations_end_at_their_limit() {
    let mut prefixes = OPEN.to_owned();
    for index in 0..100_000 {
        write!(prefixes, "<Prefix name=\"p{index}\" IRI=\"urn:p\"/>").unwrap();
    }
    assert!(matches!(
        error(&prefixes, config()).await,
        Error::Prefix(PrefixDeclarationError::Limit { limit: 64 })
    ));
    let mut attributes = "<Ontology".to_owned();
    for index in 0..4_000 {
        write!(attributes, " a{index}=\"\"").unwrap();
    }
    attributes.push('>');
    assert!(matches!(
        error(&attributes, config()).await,
        Error::Unsupported("attribute")
    ));
}

/// Entities that refer to one another end at the limits for their text and
/// their depth. What remains is one long entity used often.
#[tokio::test]
async fn entities_cannot_multiply() {
    let mut declarations = String::from("<!ENTITY a0 'hahahahaha'>");
    for level in 1..10 {
        let previous = format!("&a{};", level - 1).repeat(10);
        write!(declarations, "<!ENTITY a{level} '{previous}'>").unwrap();
    }
    let document = format!("<!DOCTYPE Ontology [{declarations}]>");
    assert!(matches!(
        error(&document, config()).await,
        Error::EntityExpansionLimit { limit: 1_048_576 }
    ));
    let mut declarations = String::from("<!ENTITY a0 'ha'>");
    for level in 1..20 {
        write!(declarations, "<!ENTITY a{level} '&a{};'>", level - 1).unwrap();
    }
    let document = format!("<!DOCTYPE Ontology [{declarations}]>");
    assert!(matches!(
        error(&document, config()).await,
        Error::EntityDepthLimit { limit: 16 }
    ));
    let long = "x".repeat(60_000);
    let entity = format!("<!DOCTYPE Ontology [<!ENTITY a \"{long}\">]>{OPEN}");
    let in_attribute = format!("{entity}<Declaration><Class IRI=\"urn:&a;&a;\"/>");
    assert!(matches!(
        error(&in_attribute, config()).await,
        Error::EventLimit { .. }
    ));
    let in_text = format!("{entity}<Import>urn:&a;&a;</Import>");
    assert!(matches!(
        error(&in_text, config()).await,
        Error::TextLimit { .. }
    ));
    // One use for each import fits every other limit.
    let repeated = format!("{entity}{}", "<Import>u:&a;</Import>".repeat(100_000));
    assert!(matches!(
        error(&repeated, config()).await,
        Error::ExpansionLimit { .. }
    ));
}

/// The name of a namespace is no text of the axiom, but what an entity adds to
/// it is held as long as the element is open.
#[tokio::test]
async fn namespace_declarations_cannot_multiply() {
    let long = "x".repeat(60_000);
    let head = format!("<!DOCTYPE Ontology [<!ENTITY l '{long}'>]>{OPEN}");
    let one_axiom = format!(
        "{head}<EquivalentClasses>{}",
        "<Class IRI='urn:a' xmlns:p='&l;'/>".repeat(1_000)
    );
    assert!(matches!(
        error(&one_axiom, config()).await,
        Error::AxiomTextLimit { .. }
    ));
    let many_axioms = format!(
        "{head}{}",
        "<Declaration xmlns:p='&l;'><Class IRI='urn:a'/></Declaration>".repeat(5_000)
    );
    assert!(matches!(
        error(&many_axioms, config()).await,
        Error::ExpansionLimit { .. }
    ));
    // One that is written out counts for nothing.
    let written = "<Class IRI='urn:a' xmlns:p='urn:a-long-name-of-a-namespace'/>";
    let axiom = format!(
        "<EquivalentClasses>{}</EquivalentClasses>",
        written.repeat(1_000)
    );
    let config = config().with_axiom_text_limit(size(5_000));
    let document = format!("{OPEN}{axiom}</Ontology>");
    let events = common::read_all(document.as_bytes(), &config).await;
    assert!(events.is_ok());
}

/// An attribute default stands for as much as an entity: it counts for the
/// tag, for the axiom and for the document.
#[tokio::test]
async fn attribute_defaults_cannot_multiply() {
    let long = "x".repeat(60_000);
    let head = |list: &str| format!("<!DOCTYPE Ontology [{list}]>{OPEN}");
    let base = head(&format!("<!ATTLIST Class xml:base CDATA 'urn:{long}'>"));
    let one_axiom = format!(
        "{base}<EquivalentClasses>{}",
        "<Class IRI=\"urn:a\"/>".repeat(1_000)
    );
    assert!(matches!(
        error(&one_axiom, config()).await,
        Error::AxiomTextLimit { .. }
    ));
    let many_axioms = format!(
        "{base}{}",
        "<Declaration><Class IRI=\"urn:a\"/></Declaration>".repeat(100_000)
    );
    assert!(matches!(
        error(&many_axioms, config()).await,
        Error::ExpansionLimit { .. }
    ));
    let two = head(&format!(
        "<!ENTITY l '{long}'><!ATTLIST Class IRI CDATA 'urn:&l;' xml:base CDATA 'urn:&l;'>"
    ));
    assert!(matches!(
        error(&format!("{two}<Declaration><Class/>"), config()).await,
        Error::EventLimit { .. }
    ));
}

/// A short name can stand for a long namespace, base or scope.
#[tokio::test]
async fn short_names_of_long_iris_end_at_the_axiom_text_limit() {
    let long = "x".repeat(60_000);
    let names = "<Class abbreviatedIRI=\"p:a\"/>".repeat(1_000);
    let prefixed =
        format!("{OPEN}<Prefix name=\"p\" IRI=\"urn:{long}\"/><EquivalentClasses>{names}");
    assert!(matches!(
        error(&prefixed, config()).await,
        Error::AxiomTextLimit { limit: 4_194_304 }
    ));
    let references = "<Class IRI=\"#a\"/>".repeat(1_000);
    let based = format!("{OPEN}<EquivalentClasses xml:base=\"urn:{long}\">{references}");
    assert!(matches!(
        error(&based, config().with_axiom_text_limit(size(100_000))).await,
        Error::AxiomTextLimit { limit: 100_000 }
    ));
    // Many small axioms pass that limit, and end at the one of the document.
    let axiom = format!(
        "<EquivalentClasses>{}</EquivalentClasses>",
        names[..29 * 40].to_owned()
    );
    let many = format!(
        "{OPEN}<Prefix name=\"p\" IRI=\"urn:{long}\"/>{}",
        axiom.repeat(200)
    );
    assert!(matches!(
        error(&many, config()).await,
        Error::ExpansionLimit { .. }
    ));
}

#[tokio::test]
async fn nested_bases_cannot_grow_without_end() {
    let step = format!("<ObjectComplementOf xml:base=\"{}/\">", "x".repeat(30_000));
    let document = format!(
        "{OPEN}<SubClassOf xml:base=\"http://example.org/\">{}",
        step.repeat(10)
    );
    assert!(matches!(
        error(&document, config()).await,
        Error::BaseLimit { limit: 65_536 }
    ));
}

/// A fragment plays no part in the base, but it is kept with it.
#[tokio::test]
async fn the_fragment_of_a_base_counts_for_its_limits() {
    let part = "x".repeat(30_000);
    let root = OPEN.strip_suffix('>').unwrap();
    let long = format!(
        "<!DOCTYPE Ontology [<!ENTITY e \"{part}\">]>{root} xml:base=\"urn:a#&e;&e;&e;\"/>"
    );
    assert!(matches!(
        error(&long, config()).await,
        Error::EventLimit { limit: 65_536 }
    ));
    let step = format!("<ObjectComplementOf xml:base=\"urn:a#{part}\">");
    let nested = format!("{OPEN}<SubClassOf>{}", step.repeat(10));
    assert!(matches!(
        error(&nested, config().with_axiom_text_limit(size(200_000))).await,
        Error::AxiomTextLimit { limit: 200_000 }
    ));
}

const SAMPLE: &str = "<?xml version=\"1.0\"?>\n<!DOCTYPE Ontology [<!ENTITY e \"urn:e\">]>\n\
    <Ontology xmlns=\"http://www.w3.org/2002/07/owl#\" xml:base=\"http://example.org/\" \
    ontologyIRI=\"o\"><Prefix name=\"p\" IRI=\"&e;:\"/><Import>i&amp;j</Import>\
    <Annotation><AnnotationProperty IRI=\"a\"/><Literal xml:lang=\"en\">é<![CDATA[x]]></Literal>\
    </Annotation><!-- c --><SubClassOf><Class abbreviatedIRI=\"p:c\"/><ObjectIntersectionOf>\
    <Class IRI=\"#d\"/><ObjectMinCardinality cardinality=\"2\"><ObjectInverseOf>\
    <ObjectProperty IRI=\"q\"/></ObjectInverseOf></ObjectMinCardinality></ObjectIntersectionOf>\
    </SubClassOf><ClassAssertion><Class IRI=\"c\"/><AnonymousIndividual nodeID=\"b\"/>\
    </ClassAssertion></Ontology>\n";

async fn check_every_division(document: &[u8], whole: &Outcome) {
    for piece in [1, 5] {
        let divided = outcome(Pieces::new(document, piece), config()).await;
        assert_eq!(&divided, whole, "{}", String::from_utf8_lossy(document));
    }
}

#[tokio::test]
async fn a_document_cut_anywhere_is_refused() {
    let document = SAMPLE.as_bytes();
    let whole = outcome(Pieces::new(document, document.len()), config()).await;
    assert_eq!(whole, (6, None));
    let end = SAMPLE.trim_end().len();
    for cut in 0..end {
        let part = &document[..cut];
        let whole = outcome(Pieces::new(part, cut.max(1)), config()).await;
        assert!(whole.1.is_some(), "cut at {cut}");
        check_every_division(part, &whole).await;
    }
}

#[tokio::test]
async fn damaged_documents_are_read_or_refused() {
    const INTERESTING: &[u8] = b"<>/&;\"'=:[]!?-#\0\r\n \xff\xc3aO";
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut random = |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        usize::try_from(state % below as u64).unwrap()
    };
    for _ in 0..4_000 {
        let mut document = SAMPLE.as_bytes().to_vec();
        for _ in 0..=random(4) {
            let at = random(document.len());
            match random(4) {
                0 => document[at] = INTERESTING[random(INTERESTING.len())],
                1 => document.insert(at, INTERESTING[random(INTERESTING.len())]),
                2 => {
                    document.remove(at);
                }
                _ => {
                    let end = (at + random(80)).min(document.len());
                    let copy = document[at..end].to_vec();
                    let to = random(document.len());
                    document.splice(to..to, copy);
                }
            }
        }
        let whole = outcome(Pieces::new(&document, document.len()), config()).await;
        check_every_division(&document, &whole).await;
    }
}
