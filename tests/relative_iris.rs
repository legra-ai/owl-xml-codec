//! Relative IRIs in documents whose own base is not known.

mod common;

use std::num::NonZeroUsize;

use common::{read_all, read_until_error};
use iri_rfc3987::Iri;
use owl_xml_codec::{Config, Error, OntologyEvent, OwlXmlReader, ReaderBuffers};

fn size() -> NonZeroUsize {
    NonZeroUsize::new(1 << 20).unwrap()
}

fn based(base: &str) -> Config {
    Config::new(Iri::parse_owned(base.to_owned()).unwrap(), size())
}

fn ontology(attributes: &str, members: &str) -> String {
    format!(r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#" {attributes}>{members}</Ontology>"#)
}

const CUP: &str = r##"<Declaration><Class IRI="#Cup"/></Declaration>"##;

/// Every place that has an IRI, with the relative one that it has.
const PLACES: [(&str, &str, &str); 8] = [
    (r#"ontologyIRI="shop""#, "", "shop"),
    (r#"ontologyIRI="urn:shop" versionIRI="1.0""#, "", "1.0"),
    ("", r##"<Prefix name="ex" IRI="#"/>"##, "#"),
    ("", "<Import>\n  /units </Import>", "/units"),
    ("", CUP, "#Cup"),
    (
        "",
        r#"<Annotation><AnnotationProperty IRI="urn:p"/><IRI> ../a?b </IRI></Annotation>"#,
        "../a?b",
    ),
    (
        "",
        r#"<Annotation><AnnotationProperty IRI="urn:p"/><Literal datatypeIRI="t">1</Literal></Annotation>"#,
        "t",
    ),
    (r#"xml:base="shop/""#, "", "shop/"),
];

#[tokio::test]
async fn without_a_base_every_relative_iri_is_refused() {
    let config = Config::without_base(size());
    for (attributes, members, expected) in PLACES {
        let document = ontology(attributes, members);
        let result = read_all(document.as_bytes(), &config).await;
        let Err(Error::RelativeIri { reference }) = &result else {
            panic!("{document}: {result:?}");
        };
        assert_eq!(&**reference, expected);
        let text = format!("relative IRI <{expected}> without a base");
        assert_eq!(result.unwrap_err().to_string(), text);
        // The same document has a meaning as soon as it has a base.
        let config = based("http://example.com/shop");
        read_all(document.as_bytes(), &config).await.unwrap();
    }
}

#[tokio::test]
async fn the_error_has_a_position_and_leaves_the_events_before_it() {
    let document = ontology("", &format!("\n{}\n  {CUP}", CUP.replace('#', "urn:")));
    let config = Config::without_base(size());
    let (events, result) = read_until_error(document.as_bytes(), &config).await;
    assert_eq!(events.len(), 2);
    assert!(matches!(result, Err(Error::RelativeIri { .. })));
    let mut reader = OwlXmlReader::new(document.as_bytes(), config);
    while let Ok(Some(_)) = reader.next_event().await {}
    assert_eq!(reader.error_position().unwrap().line().get(), 3);
}

#[tokio::test]
async fn a_base_in_the_document_counts_where_it_stands() {
    let config = Config::without_base(size());
    let class = |iri: &str| {
        let document = ontology("", &CUP.replace("#Cup", iri));
        async move {
            read_all(document.as_bytes(), &based("urn:x"))
                .await
                .unwrap()
        }
    };
    let root = ontology(r#"xml:base="http://example.com/shop""#, CUP);
    let read = read_all(root.as_bytes(), &config).await.unwrap();
    assert_eq!(read, class("http://example.com/shop#Cup").await);

    let inside = CUP.replace("<Class", r#"<Class xml:base="http://example.com/tea""#);
    let document = ontology("", &inside);
    let read = read_all(document.as_bytes(), &config).await.unwrap();
    assert_eq!(read, class("http://example.com/tea#Cup").await);

    let after = ontology("", &format!("{inside}{CUP}"));
    let result = read_all(after.as_bytes(), &config).await;
    assert!(
        matches!(result, Err(Error::RelativeIri { .. })),
        "{result:?}"
    );
}

#[tokio::test]
async fn an_invalid_iri_is_no_relative_one() {
    let document = ontology("", &CUP.replace("#Cup", "#a b"));
    let result = read_all(document.as_bytes(), &Config::without_base(size())).await;
    assert!(matches!(result, Err(Error::Element(_))), "{result:?}");
}

/// The tables of repeated IRIs hold what an earlier document resolved.
#[tokio::test]
async fn reused_buffers_do_not_lend_a_base() {
    let document = ontology("", CUP);
    let mut first = OwlXmlReader::new(document.as_bytes(), based("http://example.com/shop"));
    while first.next_event().await.unwrap().is_some() {}
    let config = Config::without_base(size());
    let mut second = OwlXmlReader::with_buffers(document.as_bytes(), config, first.into_buffers());
    assert!(matches!(
        second.next_event().await,
        Ok(Some(OntologyEvent::Ontology(_)))
    ));
    let result = second.next_event().await;
    assert!(
        matches!(result, Err(Error::RelativeIri { .. })),
        "{result:?}"
    );
    let _: ReaderBuffers = second.into_buffers();
}

/// The fragment of a base plays no part, in RFC 3986 and in `xml:base`.
#[tokio::test]
async fn a_base_can_have_a_fragment() {
    for (reference, expected) in [
        ("Cup", "http://example.com/a/Cup"),
        ("#Cup", "http://example.com/a/shop#Cup"),
        ("", "http://example.com/a/shop"),
        ("?q", "http://example.com/a/shop?q"),
    ] {
        let class = |iri| format!(r#"<Declaration><Class IRI="{iri}"/></Declaration>"#);
        let member = class(reference);
        let expected = ontology("", &class(expected));
        let config = Config::without_base(size());
        let expected = read_all(expected.as_bytes(), &config).await.unwrap();
        for fragment in ["", "#", "#top"] {
            let base = format!("http://example.com/a/shop{fragment}");
            let in_document = ontology(&format!(r#"xml:base="{base}""#), &member);
            let from_caller = ontology("", &member);
            for (document, config) in [
                (in_document, Config::without_base(size())),
                (from_caller, based(&base)),
            ] {
                let events = read_all(document.as_bytes(), &config).await.unwrap();
                assert_eq!(events, expected, "{document}");
            }
        }
    }
}
