//! The IRIs that the OWL API reads in its own way, compared with what three
//! versions of it do read. `tests/owl_api/SOURCE.md` tells how that was made.

mod common;

use std::collections::BTreeSet;
use std::num::NonZeroUsize;
use std::ops::ControlFlow;
use std::sync::{Arc, Mutex};

use common::read_all;
use iri_rfc3987::Iri;
use owl_xml_codec::{
    Config, Error, IriReadings, OntologyEvent, OwlXmlReader, OwlXmlWriter, WriteLimits,
};

macro_rules! documents {
    ($($name:literal),* $(,)?) => {
        [$(($name, include_str!(concat!("owl_api/", $name, ".owx")))),*]
    };
}

const DOCUMENTS: [(&str, &str); 15] = documents![
    "base-hash",
    "base-host",
    "base-plain",
    "base-query",
    "base-slash",
    "base-urn",
    "import",
    "ontology-iri",
    "prefix",
    "values",
    "written-dash",
    "written-ends-in-hash",
    "written-ends-in-slash",
    "written-hash",
    "written-slash",
];
const NESTED: &str = include_str!("owl_api/nested-base.owx");
const VERSIONS: [(&str, &str); 3] = [
    ("4.5.29", include_str!("owl_api/4.5.29.txt")),
    ("5.1.20", include_str!("owl_api/5.1.20.txt")),
    ("5.5.1", include_str!("owl_api/5.5.1.txt")),
];
const RDFS_LABEL: &str = "<http://www.w3.org/2000/01/rdf-schema#label>";
const XSD_STRING: &str = "http://www.w3.org/2001/XMLSchema#string";

fn size(bytes: usize) -> NonZeroUsize {
    NonZeroUsize::new(bytes).unwrap()
}

fn config() -> Config {
    Config::without_base(size(1 << 20))
}

/// The events of a document, each with the readings that came before it.
async fn read(document: &str) -> Vec<(OntologyEvent, Vec<IriReadings>)> {
    let found = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&found);
    let mut reader =
        OwlXmlReader::new(document.as_bytes(), config()).with_owl_api_readings(move |readings| {
            sink.lock().unwrap().push(readings);
            ControlFlow::Continue(())
        });
    let mut events = Vec::new();
    while let Some(event) = reader.next_event().await.unwrap() {
        events.push((event, std::mem::take(&mut *found.lock().unwrap())));
    }
    assert!(found.lock().unwrap().is_empty());
    events
}

/// The IRIs of one event, other than that of the type of plain text.
async fn iris(event: &OntologyEvent) -> Vec<String> {
    let limits = WriteLimits {
        event_bytes: size(1 << 20),
        prefixes: 8,
    };
    let mut writer = OwlXmlWriter::new(Vec::new(), limits);
    let id = owl_structural_model::OntologyId::try_new(None, None).unwrap();
    writer
        .write_event(&OntologyEvent::Ontology(id))
        .await
        .unwrap();
    writer.write_event(event).await.unwrap();
    let text = String::from_utf8(writer.into_inner()).unwrap();
    let between = |start: &str, end: &str| {
        let parts = text.split(start).skip(1);
        let iris = parts.filter_map(|it| Some(it.split_once(end)?.0.to_owned()));
        iris.collect::<Vec<_>>()
    };
    let mut iris = between("IRI=\"", "\"");
    iris.extend(between("<IRI>", "</IRI>"));
    iris.extend(between("<Import>", "</Import>"));
    iris.retain(|iri| iri != XSD_STRING);
    iris
}

/// What a version read in a document: its lines.
fn section<'a>(results: &'a str, name: &str) -> impl Iterator<Item = &'a str> {
    let heading = format!("== {name}.owx");
    let lines = results.lines().skip_while(move |line| *line != heading);
    lines.skip(1).take_while(|line| !line.starts_with("== "))
}

/// The IRIs in the axioms and imports that a version read.
fn owl_api_iris(results: &str, name: &str) -> BTreeSet<String> {
    let lines = section(results, name).filter(|line| {
        let mut kinds = ["Declaration", "AnnotationAssertion", "Import"].iter();
        kinds.any(|kind| line.starts_with(kind))
    });
    let mut iris = BTreeSet::new();
    for line in lines {
        let line = line.replace("rdfs:label", RDFS_LABEL);
        let parts = line.split('<').skip(1);
        iris.extend(parts.map(|it| it.split_once('>').unwrap().0.to_owned()));
    }
    iris
}

#[tokio::test]
async fn the_reported_readings_are_those_of_the_owl_api() {
    for (name, document) in DOCUMENTS {
        let mut expected = BTreeSet::new();
        for (event, readings) in read(document).await {
            if matches!(
                event,
                OntologyEvent::Ontology(_) | OntologyEvent::Prefix { .. }
            ) {
                continue;
            }
            let mut iris = iris(&event).await;
            for reading in &readings {
                assert_ne!(reading.resolved.as_str(), reading.owl_api);
                let at = iris.iter().position(|it| it == reading.resolved.as_str());
                iris[at.expect("the event has the resolved IRI")].clone_from(&reading.owl_api);
            }
            expected.extend(iris);
        }
        assert!(!expected.is_empty(), "{name}");
        for (version, results) in VERSIONS {
            assert_eq!(expected, owl_api_iris(results, name), "{name} {version}");
        }
    }
}

/// What each document has as `(written, resolved, OWL API)`.
async fn differences(document: &str) -> Vec<(String, String, String)> {
    let events = read(document).await;
    let readings = events.into_iter().flat_map(|(_, readings)| readings);
    let texts = readings.map(|it| (it.written, it.resolved.as_str().to_owned(), it.owl_api));
    texts.collect()
}

fn text(texts: [&str; 3]) -> (String, String, String) {
    let [written, resolved, owl_api] = texts.map(str::to_owned);
    (written, resolved, owl_api)
}

fn document(name: &str) -> &'static str {
    let mut all = DOCUMENTS.iter();
    all.find(|(it, _)| *it == name).unwrap().1
}

/// The OWL API writes these itself and reads them back as they were.
#[tokio::test]
async fn files_of_the_owl_api_differ_unless_the_names_have_a_hash_or_the_address_a_slash() {
    for (name, expected) in [
        ("written-hash", None),
        ("written-ends-in-slash", None),
        (
            "written-slash",
            Some([
                "/Teapot",
                "http://example.com/Teapot",
                "http://example.com/shop/Teapot",
            ]),
        ),
        (
            "written-dash",
            Some([
                "-Teapot",
                "http://example.com/-Teapot",
                "http://example.com/shop-Teapot",
            ]),
        ),
        (
            "written-ends-in-hash",
            Some([
                "Teapot",
                "http://example.com/Teapot",
                "http://example.com/shop#Teapot",
            ]),
        ),
    ] {
        // In the declaration and in the label.
        let expected = expected.map_or(Vec::new(), |it| vec![text(it), text(it)]);
        assert_eq!(differences(document(name)).await, expected, "{name}");
    }
}

/// The OWL API does not resolve these at all.
#[tokio::test]
async fn an_address_and_a_facet_stay_relative_for_the_owl_api() {
    assert_eq!(
        differences(document("ontology-iri")).await,
        [
            text(["ontology", "http://example.com/shop/ontology", "ontology"]),
            text(["1.0", "http://example.com/shop/1.0", "1.0"]),
        ]
    );
    let read_by_5 = section(VERSIONS[2].1, "ontology-iri").collect::<Vec<_>>();
    assert!(read_by_5.contains(&"ID OntologyID(OntologyIRI(<ontology>) VersionIRI(<1.0>))"));

    // It refuses a relative facet: `Unknown facet: #minInclusive`.
    let document = r##"<Ontology xmlns="http://www.w3.org/2002/07/owl#" xml:base="http://www.w3.org/2001/XMLSchema">
<DataPropertyRange><DataProperty IRI="urn:p"/><DatatypeRestriction><Datatype IRI="#integer"/><FacetRestriction facet="#minInclusive"><Literal datatypeIRI="#integer">1</Literal></FacetRestriction></DatatypeRestriction></DataPropertyRange>
</Ontology>"##;
    let facet = [
        "#minInclusive",
        "http://www.w3.org/2001/XMLSchema#minInclusive",
        "#minInclusive",
    ];
    assert_eq!(differences(document).await, [text(facet)]);
}

#[tokio::test]
async fn a_name_counts_and_not_the_declaration_of_its_prefix() {
    // `ex:` has the namespace `terms#`, for which both readings are the same.
    assert_eq!(
        differences(document("prefix")).await,
        ["up:Teapot", "up:Pot"].map(|name| {
            let local = &name[3..];
            (
                name.to_owned(),
                format!("http://example.com/terms#{local}"),
                format!("http://example.com/shop//terms#{local}"),
            )
        })
    );
}

/// The OWL API remembers what it made of a text, and not under which base. So
/// it reads the second `#Teapot` as the first, which is not reported.
#[tokio::test]
async fn a_text_under_two_bases_is_reported_as_if_it_were_there_once() {
    let relative = ["#Cup", "http://example.com/c#Cup", "/c#Cup"];
    assert_eq!(differences(NESTED).await, [text(relative)]);
    for (version, results) in VERSIONS {
        assert_eq!(
            owl_api_iris(results, "nested-base"),
            BTreeSet::from(["/c#Cup", "http://example.com/a#Teapot"].map(str::to_owned)),
            "{version}"
        );
    }
}

#[tokio::test]
async fn a_caller_can_stop_at_the_first_one() {
    let document = document("written-slash");
    let mut reader = OwlXmlReader::new(document.as_bytes(), config())
        .with_owl_api_readings(|_| ControlFlow::Break(()));
    let error = loop {
        match reader.next_event().await {
            Ok(Some(event)) => assert!(!matches!(event, OntologyEvent::Axiom(_))),
            Ok(None) => panic!("the document was read to its end"),
            Err(error) => break error,
        }
    };
    assert_eq!(
        error.to_string(),
        "relative IRI \"/Teapot\" means <http://example.com/Teapot>, but the OWL API reads it as \
         <http://example.com/shop/Teapot>"
    );
    let Error::IriReadings(readings) = error else {
        panic!("{error:?}");
    };
    let line = document.lines().position(|line| line.contains("/Teapot\""));
    let position = readings.position;
    assert_eq!(position.line().get(), line.unwrap() as u64 + 1);
    let at = usize::try_from(position.byte_offset()).unwrap();
    assert!(document[at..].starts_with("<Class IRI=\"/Teapot\"/>"));
    assert_eq!(reader.error_position(), Some(position));
    assert!(matches!(reader.next_event().await, Err(Error::Failed)));
}

#[tokio::test]
async fn the_events_are_the_same_with_and_without_a_receiver() {
    for (name, document) in DOCUMENTS {
        let plain = read_all(document.as_bytes(), &config()).await.unwrap();
        let events = read(document).await.into_iter().map(|(event, _)| event);
        assert_eq!(events.collect::<Vec<_>>(), plain, "{name}");
    }
}

/// Without `xml:base` the OWL API uses the address of the file, which is the
/// base that the caller gives.
#[tokio::test]
async fn the_base_of_the_caller_counts_as_that_of_the_file() {
    let document = r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><Declaration><Class IRI="Pot"/></Declaration></Ontology>"#;
    let base = Iri::parse_owned("file:/tmp/shop.owx".to_owned()).unwrap();
    let config = Config::new(base, size(1 << 20));
    let mut reader = OwlXmlReader::new(document.as_bytes(), config)
        .with_owl_api_readings(|_| ControlFlow::Break(()));
    let mut result = reader.next_event().await;
    while matches!(result, Ok(Some(_))) {
        result = reader.next_event().await;
    }
    let Err(Error::IriReadings(readings)) = result else {
        panic!("{result:?}");
    };
    assert_eq!(readings.owl_api, "file:/tmp/shop.owxPot");
}

/// The error keeps the whole IRIs, for a program. Its message does not.
#[tokio::test]
async fn the_message_about_long_iris_stays_short() {
    let long = "a".repeat(100_000);
    let document = document("written-slash").replace("/Teapot", &format!("/{long}"));
    let mut reader = OwlXmlReader::new(document.as_bytes(), config())
        .with_owl_api_readings(|_| ControlFlow::Break(()));
    let error = loop {
        match reader.next_event().await {
            Ok(event) => assert!(event.is_some(), "the document was read to its end"),
            Err(error) => break error,
        }
    };
    let text = error.to_string();
    let written = format!("\"/{}…{}\"", &long[..99], &long[..60]);
    assert!(text.contains(&written), "{text}");
    assert_eq!(text.matches('…').count(), 3, "{text}");
    let Error::IriReadings(readings) = error else {
        panic!("{error:?}");
    };
    assert_eq!(readings.written.len(), long.len() + 1);
}

/// A reader can go to another thread.
#[test]
fn a_receiver_keeps_the_reader_send() {
    fn check<T: Send>(_: &T) {}
    check(
        &OwlXmlReader::new(&b""[..], config()).with_owl_api_readings(|_| ControlFlow::Continue(())),
    );
}
