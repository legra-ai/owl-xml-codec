//! Futures dropped at every point where they can wait.

mod common;

use std::future::Future;
use std::io;
use std::num::NonZeroUsize;
use std::pin::{Pin, pin};
use std::task::{Context, Poll, Waker};

use common::pieces::Pieces;
use iri_rfc3987::Iri;
use owl_xml_codec::{
    Config, Error, OntologyEvent, OwlXmlReader, OwlXmlWriter, WriteError, WriteLimits,
};
use tokio::io::AsyncWrite;

const DOCUMENT: &str = "<Ontology xmlns=\"http://www.w3.org/2002/07/owl#\" ontologyIRI=\"urn:o\">\
    <Import>urn:i</Import><Declaration><Class IRI=\"urn:c\"/></Declaration></Ontology>";

/// Polls until the future has waited more than `waits` times, and drops it
/// then. Counts down the times it did wait.
fn poll_for<F: Future>(future: F, waits: &mut usize) -> Option<F::Output> {
    let mut future = pin!(future);
    let mut cx = Context::from_waker(Waker::noop());
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(output) => return Some(output),
            Poll::Pending if *waits == 0 => return None,
            Poll::Pending => *waits -= 1,
        }
    }
}

fn reader() -> OwlXmlReader<Pieces<'static>> {
    let base = Iri::parse_owned("urn:document".to_owned()).unwrap();
    let config = Config::new(base, NonZeroUsize::new(4096).unwrap());
    OwlXmlReader::new(Pieces::new(DOCUMENT.as_bytes(), 1).waiting(), config)
}

fn events() -> Vec<OntologyEvent> {
    let mut reader = reader();
    let mut events = Vec::new();
    while let Some(event) = poll_for(reader.next_event(), &mut usize::MAX.clone())
        .unwrap()
        .unwrap()
    {
        events.push(event);
    }
    events
}

#[test]
fn a_read_dropped_anywhere_is_reported() {
    let expected = events();
    assert_eq!(expected.len(), 3);
    for cut in 0.. {
        let mut reader = reader();
        let mut waits = cut;
        let mut read = Vec::new();
        let dropped = loop {
            match poll_for(reader.next_event(), &mut waits) {
                Some(Ok(Some(event))) => read.push(event),
                Some(Ok(None)) => break false,
                Some(Err(error)) => panic!("{error}"),
                None => break true,
            }
        };
        assert!(expected.starts_with(&read));
        if !dropped {
            assert!(cut > DOCUMENT.len());
            return;
        }
        let mut next = || poll_for(reader.next_event(), &mut usize::MAX.clone()).unwrap();
        assert!(matches!(next(), Err(Error::Interrupted)));
        assert!(matches!(next(), Err(Error::Failed)));
        assert_eq!(reader.error_position(), None);
    }
}

/// Takes one byte per write, and lets every call wait once.
#[derive(Default)]
struct Drip {
    taken: Vec<u8>,
    waited: bool,
}

impl Drip {
    fn wait(&mut self) -> bool {
        self.waited = !self.waited;
        self.waited
    }
}

impl AsyncWrite for Drip {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        if self.wait() {
            return Poll::Pending;
        }
        self.taken.extend(bytes.first());
        Poll::Ready(Ok(bytes.len().min(1)))
    }

    fn poll_flush(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        if self.wait() {
            return Poll::Pending;
        }
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.poll_flush(cx)
    }
}

/// Writes all events, or stops where a future is dropped.
fn write(events: &[OntologyEvent], mut waits: usize) -> (OwlXmlWriter<Drip>, bool) {
    let limits = WriteLimits {
        event_bytes: NonZeroUsize::new(4096).unwrap(),
        prefixes: 4,
    };
    let mut writer = OwlXmlWriter::new(Drip::default(), limits);
    for event in events {
        match poll_for(writer.write_event(event), &mut waits) {
            Some(written) => written.unwrap(),
            None => return (writer, false),
        }
    }
    let finished = poll_for(writer.finish(), &mut waits);
    let complete = finished.is_some();
    if let Some(finished) = finished {
        finished.unwrap();
    }
    (writer, complete)
}

#[test]
fn a_write_dropped_anywhere_stops_the_writer() {
    let events = events();
    let (writer, complete) = write(&events, usize::MAX);
    assert!(complete);
    let expected = writer.into_inner().taken;
    for cut in 0.. {
        let (mut writer, complete) = write(&events, cut);
        if complete {
            assert!(cut >= expected.len());
            return;
        }
        let mut waits = usize::MAX;
        assert!(matches!(
            poll_for(writer.write_event(&events[2]), &mut waits),
            Some(Err(WriteError::Stopped))
        ));
        assert!(matches!(
            poll_for(writer.finish(), &mut waits),
            Some(Err(WriteError::Stopped))
        ));
        assert!(expected.starts_with(&writer.into_inner().taken));
    }
}
