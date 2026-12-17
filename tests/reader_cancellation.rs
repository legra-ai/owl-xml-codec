//! A dropped pending pull is reported, never silently skipped.
use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use owl_xml_codec::{Config, Error, OwlXmlReader};
use tokio::io::AsyncWriteExt;

fn config() -> Config {
    Config::new(
        Iri::parse_owned("urn:document".to_owned()).unwrap(),
        NonZeroUsize::new(1 << 16).unwrap(),
    )
}

#[tokio::test]
async fn the_call_after_a_dropped_pull_is_interrupted_then_failed() {
    let (mut writer, source) = tokio::io::duplex(256);
    let mut reader = OwlXmlReader::new(source, config());
    // The ontology start tag and half of a member element are available.
    writer
        .write_all(
            br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#" ontologyIRI="urn:o"><Declaration><Cla"#,
        )
        .await
        .unwrap();
    let mut cx = Context::from_waker(Waker::noop());
    let mut completed = 0;
    loop {
        let mut pull = pin!(reader.next_event());
        match pull.as_mut().poll(&mut cx) {
            Poll::Ready(event) => {
                assert!(event.unwrap().is_some());
                completed += 1;
            }
            // The tokenizer consumed the partial element; the pull is dropped.
            Poll::Pending => break,
        }
    }
    assert!(completed <= 1);
    writer
        .write_all(br#"ss IRI="urn:C"/></Declaration></Ontology>"#)
        .await
        .unwrap();
    drop(writer);
    assert!(matches!(reader.next_event().await, Err(Error::Interrupted)));
    assert!(matches!(reader.next_event().await, Err(Error::Failed)));
}

#[tokio::test]
async fn completed_pulls_are_not_interruptions() {
    let source = br#"<Ontology xmlns="http://www.w3.org/2002/07/owl#" ontologyIRI="urn:o">
      <Declaration><Class IRI="urn:C"/></Declaration>
    </Ontology>"#;
    let mut reader = OwlXmlReader::new(source.as_slice(), config());
    let mut events = 0;
    while reader.next_event().await.unwrap().is_some() {
        events += 1;
    }
    assert_eq!(events, 2);
    assert!(reader.next_event().await.unwrap().is_none());
}
