//! Reading under every memory budget: same events, same promptness.

mod common;

use std::num::NonZeroUsize;
use std::pin::{Pin, pin};
use std::task::{Context, Poll, Waker};

use common::read_all;
use iri_rfc3987::Iri;
use owl_xml_codec::{Config, MemoryBudget, OwlXmlReader};
use tokio::io::{AsyncRead, ReadBuf};

/// Budgets from the minimum to far beyond every document below.
fn budgets() -> impl Iterator<Item = MemoryBudget> {
    let minimum = Config::MINIMUM_MEMORY_BUDGET.bytes();
    [minimum, minimum + 1, 1024, 4096, 1 << 15, 1 << 16, 1 << 22]
        .into_iter()
        .map(MemoryBudget::new)
        .chain([Config::DEFAULT_MEMORY_BUDGET])
}

fn config() -> Config {
    Config::new(
        Iri::parse_owned("urn:e:base".to_owned()).unwrap(),
        NonZeroUsize::MAX,
    )
}

/// Delivers the released bytes, then stays pending; counts its polls.
struct Stalling<'a> {
    released: &'a [u8],
    polls: usize,
}

impl AsyncRead for &mut Stalling<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        self.polls += 1;
        if self.released.is_empty() {
            return Poll::Pending;
        }
        let (now, rest) = self
            .released
            .split_at(self.released.len().min(buffer.remaining()));
        buffer.put_slice(now);
        self.released = rest;
        Poll::Ready(Ok(()))
    }
}

const HEAD: &str = "<Ontology xmlns='http://www.w3.org/2002/07/owl#' ontologyIRI='urn:o'>\
    <Prefix name='' IRI='urn:e:'/>";
const DECLARATION: &str = "<Declaration><Class abbreviatedIRI=':A'/></Declaration>";

#[test]
fn an_event_is_returned_once_its_bytes_have_arrived() {
    // Longer than the smallest input buffers.
    let label = format!(
        "<AnnotationAssertion><AnnotationProperty IRI='urn:l'/><IRI>urn:A</IRI>\
         <Literal>{}</Literal></AnnotationAssertion>",
        "x".repeat(3000)
    );
    let released = [
        (2, HEAD.to_owned()),
        (3, format!("{HEAD}{DECLARATION}")),
        (3, format!("{HEAD}{DECLARATION}<Declaration><Class")),
        (4, format!("{HEAD}{DECLARATION}{label}")),
        (5, format!("{HEAD}{DECLARATION}{label}{DECLARATION}")),
    ];
    for budget in budgets() {
        for (expected, document) in &released {
            let mut source = Stalling {
                released: document.as_bytes(),
                polls: 0,
            };
            let config = config().with_memory_budget(budget).unwrap();
            let mut reader = OwlXmlReader::new(&mut source, config);
            let mut cx = Context::from_waker(Waker::noop());
            for number in 1..=*expected {
                let pull = pin!(reader.next_event()).poll(&mut cx);
                assert!(
                    matches!(pull, Poll::Ready(Ok(Some(_)))),
                    "{budget:?} withheld event {number} of {expected}: {pull:?}"
                );
            }
            assert!(pin!(reader.next_event()).poll(&mut cx).is_pending());
        }
    }
}

#[test]
fn the_source_is_read_only_while_polled() {
    let document = format!("{HEAD}{DECLARATION}");
    for budget in budgets() {
        let mut source = Stalling {
            released: document.as_bytes(),
            polls: 0,
        };
        let config = config().with_memory_budget(budget).unwrap();
        let mut reader = OwlXmlReader::new(&mut source, config);
        drop(reader.next_event());
        let mut cx = Context::from_waker(Waker::noop());
        for _ in 0..3 {
            assert!(pin!(reader.next_event()).poll(&mut cx).is_ready());
        }
        drop(reader);
        // The document fits in one read of any budget.
        assert_eq!(source.polls, 1, "{budget:?}");
    }
}

#[tokio::test]
async fn every_budget_reads_the_same_events() {
    // Repeated and distinct names, by prefix and by a reference whose base
    // changes, and text longer than the smallest input buffers.
    let body: String = (0..3000)
        .map(|index: usize| {
            let long = "é".repeat(if index.is_multiple_of(700) { 3000 } else { 1 });
            let base = index / 1000;
            format!(
                "<SubClassOf><Class abbreviatedIRI=':C{index}'/><Class IRI='#D{}'/></SubClassOf>\
                 <SubClassOf xml:base='urn:b{base}'><Class abbreviatedIRI=':C{}'/>\
                 <Class IRI='#D1'/></SubClassOf><AnnotationAssertion>\
                 <AnnotationProperty abbreviatedIRI=':l'/><IRI>#D{index}</IRI>\
                 <Literal>{long}</Literal></AnnotationAssertion>",
                index % 7,
                index % 11,
            )
        })
        .collect();
    let document = format!("{HEAD}{body}</Ontology>");
    let expected = read_all(document.as_bytes(), &config()).await.unwrap();
    assert_eq!(expected.len(), 2 + 3 * 3000);
    for budget in budgets() {
        let config = config().with_memory_budget(budget).unwrap();
        let events = read_all(document.as_bytes(), &config).await.unwrap();
        assert!(events == expected, "{budget:?}");
    }
}

#[test]
fn a_budget_below_the_minimum_is_a_typed_error() {
    let minimum = Config::MINIMUM_MEMORY_BUDGET;
    let budget = MemoryBudget::new(minimum.bytes() - 1);
    let error = config().with_memory_budget(budget).unwrap_err();
    assert_eq!((error.requested(), error.minimum()), (budget, minimum));
}
