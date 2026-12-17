//! The reader yields the same events however the source splits its bytes.

mod common;

use std::io;
use std::num::NonZeroUsize;
use std::pin::Pin;
use std::task::{Context, Poll};

use common::read_until_error;
use iri_rfc3987::Iri;
use owl_xml_codec::Config;
use tokio::io::{AsyncRead, ReadBuf};

const PRIMER: &str = include_str!("w3c/primer-section-13.owl.xml");

/// A source that delivers at most `chunk` bytes per read.
struct Chunked<'a> {
    bytes: &'a [u8],
    chunk: usize,
}

impl AsyncRead for Chunked<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let count = self.chunk.min(buffer.remaining()).min(self.bytes.len());
        let (head, tail) = self.bytes.split_at(count);
        buffer.put_slice(head);
        self.bytes = tail;
        Poll::Ready(Ok(()))
    }
}

fn config() -> Config {
    let base = Iri::parse_owned("https://example.invalid/".to_owned()).unwrap();
    Config::new(base, NonZeroUsize::new(1 << 20).unwrap())
}

async fn assert_split_invariant(document: &str) {
    let (whole, result) = read_until_error(document.as_bytes(), &config()).await;
    assert!(result.is_ok(), "whole document: {result:?}");
    assert!(!whole.is_empty());
    for chunk in [1, 2, 3, 7, 61, 509, 4096] {
        let source = Chunked {
            bytes: document.as_bytes(),
            chunk,
        };
        let (split, result) = read_until_error(source, &config()).await;
        assert!(result.is_ok(), "chunks of {chunk}: {result:?}");
        assert_eq!(split, whole, "chunks of {chunk}");
    }
}

#[tokio::test]
async fn primer_reads_alike_in_every_chunking() {
    assert_split_invariant(PRIMER).await;
}

#[tokio::test]
async fn quoted_markup_and_references_read_alike_in_every_chunking() {
    let document = concat!(
        "<?xml version=\"1.0\"?>\n",
        "<!-- a comment > with markup -->\n",
        "<Ontology xmlns=\"http://www.w3.org/2002/07/owl#\" ",
        "xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" ",
        "xsi:schemaLocation='http://example.org/o a>b' ontologyIRI=\"http://example.org/o\">\n",
        "<Prefix name=\"ex\" IRI=\"http://example.org/o#\"/>\n",
        "<AnnotationAssertion><AnnotationProperty abbreviatedIRI=\"ex:p\"/>",
        "<IRI>http://example.org/o#s</IRI>",
        "<Literal datatypeIRI='http://www.w3.org/2001/XMLSchema#string'>",
        "a &amp; b &lt; c &#62; d<![CDATA[ <e> ]]></Literal></AnnotationAssertion>\n",
        "<Declaration><Class IRI=\"http://example.org/o#a&#x25;3Eb\" /></Declaration>\n",
        "</Ontology>\n",
    );
    assert_split_invariant(document).await;
}
