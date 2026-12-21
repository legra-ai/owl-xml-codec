//! Buffers taken from one reader and given to the next carry nothing over.

mod common;

use std::future::Future;
use std::num::NonZeroUsize;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use iri_rfc3987::Iri;
use owl_xml_codec::{Config, MemoryBudget, OntologyEvent, OwlXmlReader, ReaderBuffers};

/// Uses a DOCTYPE, bases, scopes, and every name the second document uses.
const FIRST: &str = "<?xml version='1.0'?>\
    <!DOCTYPE Ontology [<!ENTITY e 'urn:first:entity'><!ENTITY f 'f'>]>\
    <Ontology xmlns='http://www.w3.org/2002/07/owl#' xml:base='urn:first:base'\
     ontologyIRI='urn:first' versionIRI='urn:first:1'>\
    <Prefix name='' IRI='urn:first:'/><Prefix name='same' IRI='urn:same:'/>\
    <Prefix name='gone' IRI='urn:gone:'/><Import>#import</Import>\
    <Declaration><Class abbreviatedIRI=':A'/></Declaration>\
    <Declaration><Class abbreviatedIRI='same:A'/></Declaration>\
    <Declaration><Class abbreviatedIRI='gone:A'/></Declaration>\
    <SubClassOf><Class IRI='#A'/><Class IRI='&e;'/></SubClassOf>\
    <SubClassOf xml:base='urn:other'><Class IRI='#A'/><Class IRI='#B'/></SubClassOf>\
    <AnnotationAssertion><AnnotationProperty abbreviatedIRI=':l'/>\
    <AnonymousIndividual nodeID='_:n'/><Literal xml:lang='en'>é &amp; &f;</Literal>\
    </AnnotationAssertion></Ontology>";

const SECOND: &str = "<Ontology xmlns='http://www.w3.org/2002/07/owl#' ontologyIRI='urn:second'>\
    <Prefix name='same' IRI='urn:same:'/><Prefix name='' IRI='urn:second:'/>\
    <Declaration><Class abbreviatedIRI=':A'/></Declaration>\
    <Declaration><Class abbreviatedIRI='same:A'/></Declaration>\
    <SubClassOf><Class IRI='#A'/><Class IRI='#B'/></SubClassOf>\
    <AnnotationAssertion><AnnotationProperty abbreviatedIRI=':l'/>\
    <AnonymousIndividual nodeID='_:n'/><Literal>x</Literal></AnnotationAssertion>";

fn config(name: &str) -> Config {
    Config::new(
        Iri::parse_owned(format!("urn:{name}:base")).unwrap(),
        NonZeroUsize::MAX,
    )
    .with_blank_node_scope(Iri::parse_owned(format!("urn:{name}:scope")).unwrap())
}

fn budgeted(name: &str, budget: usize) -> Config {
    config(name)
        .with_memory_budget(MemoryBudget::new(budget))
        .unwrap()
}

/// The events of a document in memory, how it ended, and the buffers.
fn drain(
    document: &[u8],
    config: Config,
    buffers: ReaderBuffers,
    pulls: usize,
) -> (Vec<OntologyEvent>, String, ReaderBuffers) {
    let mut reader = OwlXmlReader::with_buffers(document, config, buffers);
    let mut cx = Context::from_waker(Waker::noop());
    let mut events = Vec::new();
    let mut end = "abandoned".to_owned();
    for _ in 0..pulls {
        let Poll::Ready(next) = pin!(reader.next_event()).poll(&mut cx) else {
            panic!("a slice is never pending")
        };
        match next {
            Ok(Some(event)) => events.push(event),
            other => {
                end = format!("{other:?}");
                break;
            }
        }
    }
    (events, end, reader.into_buffers())
}

/// Read `second` after `first` and as a fresh reader, and compare.
#[track_caller]
fn assert_fresh(first: ReaderBuffers, second: &str, config: &Config, what: &str) -> ReaderBuffers {
    let new = ReaderBuffers::new();
    let (expected, expected_end, _) = drain(second.as_bytes(), config.clone(), new, usize::MAX);
    let (events, end, buffers) = drain(second.as_bytes(), config.clone(), first, usize::MAX);
    assert_eq!((events, end), (expected, expected_end), "{what}");
    buffers
}

#[test]
fn a_document_cut_anywhere_leaves_nothing_behind() {
    let ends = [
        format!("{SECOND}</Ontology>"),
        format!("{SECOND}<Declaration><Class abbreviatedIRI='gone:A'/></Declaration></Ontology>"),
        format!("{SECOND}<SubClassOf><Class IRI='&e;'/></SubClassOf></Ontology>"),
    ];
    for budget in [512, 1 << 16, Config::DEFAULT_MEMORY_BUDGET.bytes()] {
        for cut in 0..=FIRST.len() {
            let config = budgeted("first", budget);
            let first = &FIRST.as_bytes()[..cut];
            let (_, _, mut buffers) = drain(first, config, ReaderBuffers::new(), usize::MAX);
            for second in &ends {
                let what = format!("cut at {cut}, budget {budget}");
                buffers = assert_fresh(buffers, second, &budgeted("second", budget), &what);
            }
        }
    }
}

#[test]
fn an_abandoned_document_leaves_nothing_behind() {
    let second = format!("{SECOND}</Ontology>");
    for pulls in 0..11 {
        let new = ReaderBuffers::new();
        let (events, end, buffers) = drain(FIRST.as_bytes(), config("first"), new, pulls);
        assert_eq!((events.len(), end.as_str()), (pulls, "abandoned"));
        assert_fresh(buffers, &second, &config("second"), &format!("{pulls}"));
    }
}

#[test]
fn a_dropped_pull_leaves_nothing_behind() {
    let (mut writer, source) = tokio::io::duplex(4096);
    let mut cx = Context::from_waker(Waker::noop());
    let half = &FIRST.as_bytes()[..700];
    let write = pin!(tokio::io::AsyncWriteExt::write_all(&mut writer, half)).poll(&mut cx);
    assert!(write.is_ready());
    let mut reader = OwlXmlReader::new(source, config("first"));
    while pin!(reader.next_event()).poll(&mut cx).is_ready() {}
    let second = format!("{SECOND}</Ontology>");
    assert_fresh(reader.into_buffers(), &second, &config("second"), "dropped");
}

#[test]
fn a_smaller_budget_follows_a_larger_one() {
    let second = format!("{SECOND}</Ontology>");
    let mut buffers = ReaderBuffers::new();
    for budget in [1 << 20, 512, 1 << 16, 1024, 1 << 15] {
        (_, _, buffers) = drain(FIRST.as_bytes(), budgeted("first", budget), buffers, 99);
        buffers = assert_fresh(buffers, &second, &budgeted("second", 512), "budget");
    }
}

#[test]
fn the_primer_reads_the_same_in_reused_buffers() {
    let primer = include_str!("w3c/primer-section-13.owl.xml");
    let mut buffers = ReaderBuffers::new();
    for (end, _) in primer.match_indices('\n').step_by(9) {
        (_, _, buffers) = drain(
            &primer.as_bytes()[..end],
            config("cut"),
            buffers,
            usize::MAX,
        );
        buffers = assert_fresh(buffers, primer, &config("primer"), &format!("{end}"));
    }
}
