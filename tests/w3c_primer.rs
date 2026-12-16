use std::{collections::BTreeMap, convert::Infallible, num::NonZeroUsize};

use iri_rfc3987::Iri;
use owl_structural_model::{Axiom, ClassExpression, KeyProperties, OntologyId};
use owl_xml_codec::{Config, OntologyEvent, OwlXmlWriter, WriteLimits, read};

const PRIMER: &str = include_str!("w3c/primer-section-13.owl.xml");
const PROLOG: &str = concat!(
    "<!DOCTYPE Ontology [\n",
    "   <!ENTITY xsd \"http://www.w3.org/2001/XMLSchema#\" >\n",
    "   <!ENTITY rdfs \"http://www.w3.org/2000/01/rdf-schema#\" >\n",
    "]>\n",
);

fn size(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}

fn iri(raw: &str) -> Iri<String> {
    Iri::parse_owned(raw.to_owned()).unwrap()
}

fn config() -> Config {
    Config::new(iri("https://example.invalid/"), size(65536))
}

async fn events(source: &[u8]) -> Vec<OntologyEvent> {
    let mut events = Vec::new();
    let result = read(source, &config(), async |event| {
        events.push(event);
        Ok::<_, Infallible>(())
    })
    .await;
    assert!(result.is_ok(), "after {} events: {result:?}", events.len());
    events
}

#[tokio::test]
async fn primer_complete_ontology_round_trips_after_offline_entity_expansion() {
    let expanded = PRIMER
        .strip_prefix(PROLOG)
        .expect("pinned internal subset")
        .replace("&xsd;", "http://www.w3.org/2001/XMLSchema#")
        .replace("&rdfs;", "http://www.w3.org/2000/01/rdf-schema#");
    let parsed = events(expanded.as_bytes()).await;
    assert_eq!(parsed.len(), 117);
    assert_eq!(
        parsed[0],
        OntologyEvent::Ontology(OntologyId::named(iri("http://example.com/owl/families")))
    );
    assert_eq!(
        parsed[3],
        OntologyEvent::Import(iri("http://example.org/otherOntologies/families.owl"))
    );
    let mut kinds = BTreeMap::new();
    let mut key = None;
    for event in &parsed[4..] {
        let OntologyEvent::Axiom(axiom) = event else {
            panic!("expected an axiom, found {event:?}");
        };
        *kinds
            .entry(axiom.kind().functional_syntax_production())
            .or_insert(0) += 1;
        if matches!(axiom.as_ref(), Axiom::HasKey { .. }) {
            key = Some(axiom.as_ref());
        }
    }
    assert_eq!(
        kinds,
        BTreeMap::from([
            ("AnnotationAssertion", 1),
            ("AsymmetricObjectProperty", 1),
            ("ClassAssertion", 9),
            ("DataPropertyAssertion", 1),
            ("DataPropertyDomain", 1),
            ("DataPropertyRange", 1),
            ("DatatypeDefinition", 4),
            ("Declaration", 45),
            ("DifferentIndividuals", 1),
            ("DisjointClasses", 2),
            ("DisjointObjectProperties", 2),
            ("EquivalentClasses", 12),
            ("EquivalentDataProperties", 1),
            ("EquivalentObjectProperties", 1),
            ("FunctionalDataProperty", 1),
            ("FunctionalObjectProperty", 1),
            ("HasKey", 1),
            ("InverseFunctionalObjectProperty", 1),
            ("InverseObjectProperties", 1),
            ("IrreflexiveObjectProperty", 1),
            ("NegativeDataPropertyAssertion", 1),
            ("NegativeObjectPropertyAssertion", 2),
            ("ObjectPropertyAssertion", 1),
            ("ObjectPropertyDomain", 1),
            ("ObjectPropertyRange", 1),
            ("ReflexiveObjectProperty", 1),
            ("SameIndividual", 3),
            ("SubClassOf", 8),
            ("SubObjectPropertyOf", 5),
            ("SymmetricObjectProperty", 1),
            ("TransitiveObjectProperty", 1),
        ])
    );
    assert_eq!(
        key,
        Some(&Axiom::has_key(
            ClassExpression::named(iri("http://example.com/owl/families/Person")),
            KeyProperties::try_new(vec![], vec![iri("http://example.com/owl/families/hasSSN")])
                .unwrap(),
        ))
    );
    let mut writer = OwlXmlWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: size(4096),
            prefixes: 2,
        },
    );
    for event in &parsed {
        writer.write_event(event).await.unwrap();
    }
    writer.finish().await.unwrap();
    assert_eq!(events(&writer.into_inner()).await, parsed);
}

#[tokio::test]
async fn unadapted_primer_matches_the_expanded_event_stream() {
    let expanded = PRIMER
        .strip_prefix(PROLOG)
        .unwrap()
        .replace("&xsd;", "http://www.w3.org/2001/XMLSchema#")
        .replace("&rdfs;", "http://www.w3.org/2000/01/rdf-schema#");
    assert_eq!(
        events(PRIMER.as_bytes()).await,
        events(expanded.as_bytes()).await
    );
}
