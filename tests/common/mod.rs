//! Test drivers for the pull reader. Tests may collect fixtures in memory.

#![allow(dead_code)]

pub mod encodings;
pub mod pieces;

use std::future::Future;
use std::pin::pin;
use std::task::Poll;

use owl_xml_codec::{Config, Error, OntologyEvent, OwlXmlReader};
use tokio::io::AsyncRead;

/// Pull every ontology event of a test document.
pub async fn read_all(
    source: impl AsyncRead + Unpin,
    config: &Config,
) -> Result<Vec<OntologyEvent>, Error> {
    let mut reader = OwlXmlReader::new(source, config.clone());
    let mut events = Vec::new();
    while let Some(event) = reader.next_event().await? {
        events.push(event);
    }
    Ok(events)
}

/// Pull only the first ontology event of a test document.
pub async fn read_first(
    source: impl AsyncRead + Unpin,
    config: &Config,
) -> Result<Option<OntologyEvent>, Error> {
    OwlXmlReader::new(source, config.clone()).next_event().await
}

/// Pull events until the document ends or the reader fails.
pub async fn read_until_error(
    source: impl AsyncRead + Unpin,
    config: &Config,
) -> (Vec<OntologyEvent>, Result<(), Error>) {
    let mut reader = OwlXmlReader::new(source, config.clone());
    let mut events = Vec::new();
    loop {
        match reader.next_event().await {
            Ok(Some(event)) => events.push(event),
            Ok(None) => return (events, Ok(())),
            Err(error) => return (events, Err(error)),
        }
    }
}

/// Pull one event, failing the test if the pull waits for more input.
pub async fn pull_ready<R: AsyncRead + Unpin>(
    reader: &mut OwlXmlReader<R>,
) -> Result<Option<OntologyEvent>, Error> {
    let mut next = pin!(reader.next_event());
    std::future::poll_fn(|cx| match next.as_mut().poll(cx) {
        Poll::Ready(result) => Poll::Ready(result),
        Poll::Pending => panic!("the reader waited for input it does not need"),
    })
    .await
}

/// Pull events that the input already available determines, until the
/// document ends or the reader fails. Panics if a pull waits for more input.
pub async fn read_available(
    source: impl AsyncRead + Unpin,
    config: &Config,
) -> (Vec<OntologyEvent>, Result<(), Error>) {
    let mut reader = OwlXmlReader::new(source, config.clone());
    let mut events = Vec::new();
    loop {
        match pull_ready(&mut reader).await {
            Ok(Some(event)) => events.push(event),
            Ok(None) => return (events, Ok(())),
            Err(error) => return (events, Err(error)),
        }
    }
}
