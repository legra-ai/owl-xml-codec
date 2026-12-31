//! The events with `RelativeIris::OwlApi`, compared with what three versions of
//! the OWL API read. `tests/owl_api/SOURCE.md` tells how that was made.

mod common;

use std::collections::BTreeSet;
use std::num::NonZeroUsize;
use std::ops::ControlFlow;
use std::sync::{Arc, Mutex};

use iri_rfc3987::Iri;
use owl_xml_codec::{
    Config, Error, IriReadings, OntologyEvent, OwlXmlReader, OwlXmlWriter, RelativeIris,
    WriteLimits,
};

macro_rules! documents {
    ($($name:literal),* $(,)?) => {
        [$(($name, include_str!(concat!("owl_api/", $name, ".owx")))),*]
    };
}

/// The events have what the OWL API reads in these.
const READ: [(&str, &str); 38] = documents![
    "after-base-of-anonymous-individual",
    "after-base-of-axiom-annotation",
    "after-base-of-chain",
    "after-base-of-expression",
    "after-base-of-facet",
    "after-base-of-import",
    "after-base-of-literal",
    "after-base-of-names",
    "after-base-of-ontology-annotation",
    "after-base-of-text",
    "base-host",
    "base-plain",
    "base-query",
    "base-slash",
    "base-urn",
    "characters",
    "colon",
    "empty-prefix",
    "import",
    "no-base",
    "own-base-of-import",
    "own-base-of-literal",
    "own-base-of-text",
    "prefix",
    "prefix-redeclared-relative",
    "prefix-two-hashes",
    "spaces-in-address",
    "spaces-in-prefix",
    "spaces-in-name",
    "spaces-in-text",
    "unused-base",
    "unused-relative-base",
    "values",
    "written-dash",
    "written-ends-in-hash",
    "written-ends-in-slash",
    "written-hash",
    "written-slash",
];
/// In these, a relative IRI is not a valid absolute IRI for the OWL API, or it
/// refuses the document.
const INVALID: [(&str, &str); 12] = documents![
    "base-hash",
    "empty-base",
    "empty-ontology-iri",
    "facet",
    "ontology-iri",
    "relative-base",
    "relative-version-iri",
    "spaces-after",
    "spaces-before",
    "spaces-in-base",
    "spaces-in-datatype",
    "spaces-in-used-prefix",
];
/// These have relative IRIs under two bases, or under the base of a `Prefix`.
const TWO_BASES: [(&str, &str); 6] = documents![
    "after-base-of-prefix",
    "after-own-base",
    "nested-base",
    "own-base-of-names",
    "own-base-of-prefix",
    "prefix-two-bases",
];
/// The OWL API refuses these, for the `xml:base` of the entity.
const OWN_BASE: [(&str, &str); 4] = documents![
    "own-base-of-entity",
    "own-base-of-entity-last",
    "own-base-of-name",
    "own-base-of-property",
];
/// The OWL API refuses these, without a relative IRI. They are read as always.
const AS_THE_W3C: [(&str, &str); 2] =
    documents!["own-base-and-absolute-iri", "spaces-in-absolute-iri",];
const VERSIONS: [(&str, &str); 3] = [
    ("4.5.29", include_str!("owl_api/4.5.29.txt")),
    ("5.1.20", include_str!("owl_api/5.1.20.txt")),
    ("5.5.1", include_str!("owl_api/5.5.1.txt")),
];
const XSD: &str = "http://www.w3.org/2001/XMLSchema#";
const SMALL: &str = r##"<Ontology xmlns="http://www.w3.org/2002/07/owl#" xml:base="http://example.com/shop">
<Declaration><Class IRI="/Teapot"/></Declaration>
</Ontology>"##;

fn size(bytes: usize) -> NonZeroUsize {
    NonZeroUsize::new(bytes).unwrap()
}

fn iri(text: &str) -> Iri<String> {
    Iri::parse_owned(text.to_owned()).unwrap()
}

/// With the address that the OWL API got for each document.
fn config() -> Config {
    Config::new(iri("http://example.com/shop"), size(1 << 20)).with_blank_node_scope(iri("urn:b"))
}

/// The events of a document, or why it is refused and where.
async fn read(
    document: &str,
    config: Config,
    reading: RelativeIris,
) -> Result<Vec<OntologyEvent>, (Error, u64)> {
    let mut reader = OwlXmlReader::new(document.as_bytes(), config).with_relative_iris(reading);
    let mut events = Vec::new();
    loop {
        match reader.next_event().await {
            Ok(Some(event)) => events.push(event),
            Ok(None) => return Ok(events),
            Err(error) => {
                let position = reader.error_position().unwrap();
                match &error {
                    Error::InvalidOwlApiIri(it) => assert_eq!(it.position, position),
                    Error::TwoBases(it) => assert_eq!(it.second_position, position),
                    _ => {}
                }
                return Err((error, position.line().get()));
            }
        }
    }
}

async fn read_as_owl_api(document: &str) -> Result<Vec<OntologyEvent>, (Error, u64)> {
    read(document, config(), RelativeIris::OwlApi).await
}

/// The IRIs in one event, other than that of the type of plain text.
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
    let mut iris = Vec::new();
    for (start, end) in [
        ("IRI=\"", "\""),
        ("<IRI>", "</IRI>"),
        ("<Import>", "</Import>"),
    ] {
        let parts = text.split(start).skip(1);
        iris.extend(parts.filter_map(|it| Some(it.split_once(end)?.0.to_owned())));
    }
    iris.retain(|iri| *iri != format!("{XSD}string"));
    iris
}

/// What a version read in a document: its lines.
fn section<'a>(results: &'a str, name: &str) -> Vec<&'a str> {
    let heading = format!("== {name}.owx");
    let mut lines = results.lines().skip_while(|line| *line != heading);
    assert!(lines.next().is_some(), "{name}");
    lines.take_while(|line| !line.starts_with("== ")).collect()
}

/// The IRIs in the axioms and imports that a version read.
fn owl_api_iris(results: &str, name: &str) -> BTreeSet<String> {
    let mut iris = BTreeSet::new();
    for line in section(results, name) {
        assert_ne!(line.split(' ').next(), Some("ERROR"), "{name}");
        if line.starts_with("ID ") || line.starts_with("Prefix ") {
            continue;
        }
        let line = line
            .replace("^^xsd:string", "")
            .replace("xsd:integer", &format!("<{XSD}integer>"))
            .replace("rdfs:label", "<http://www.w3.org/2000/01/rdf-schema#label>");
        let parts = line.split('<').skip(1);
        iris.extend(parts.map(|it| it.split_once('>').unwrap().0.to_owned()));
    }
    iris
}

#[tokio::test]
async fn the_events_have_what_the_owl_api_reads() {
    for (name, document) in READ {
        let mut found = BTreeSet::new();
        for event in read_as_owl_api(document).await.unwrap() {
            if !matches!(
                event,
                // The program does not print the annotations of the ontology.
                OntologyEvent::Ontology(_)
                    | OntologyEvent::Prefix { .. }
                    | OntologyEvent::OntologyAnnotation(_)
            ) {
                found.extend(iris(&event).await);
            }
        }
        assert!(!found.is_empty(), "{name}");
        for (version, results) in VERSIONS {
            assert_eq!(found, owl_api_iris(results, name), "{name} {version}");
        }
    }
}

#[test]
fn every_document_is_in_one_list() {
    let lists = [
        &READ[..],
        &INVALID[..],
        &TWO_BASES[..],
        &OWN_BASE[..],
        &AS_THE_W3C[..],
    ];
    let mut names: Vec<_> = lists.concat().into_iter().map(|(name, _)| name).collect();
    names.sort_unstable();
    for (version, results) in VERSIONS {
        let headings = results.lines().filter_map(|it| it.strip_prefix("== "));
        let mut read: Vec<_> = headings.map(|it| it.trim_end_matches(".owx")).collect();
        read.sort_unstable();
        assert_eq!(names, read, "{version}");
    }
}

/// What the OWL API makes of each is not an IRI, so there is no event for it.
/// The IRI of the recommendation never takes its place.
#[tokio::test]
async fn a_reading_that_is_no_iri_is_an_error() {
    let mut found = Vec::new();
    for (name, document) in INVALID {
        match read_as_owl_api(document).await {
            Err((Error::InvalidOwlApiIri(readings), line)) => {
                let IriReadings {
                    written, owl_api, ..
                } = *readings;
                found.push(format!("{name}:{line}: \"{written}\" <{owl_api}>"));
            }
            other => panic!("{name}: {other:?}"),
        }
        read(document, config(), RelativeIris::W3c).await.unwrap();
    }
    assert_eq!(
        found,
        [
            r##"base-hash:3: "#Teapot" <http://example.com/shop##Teapot>"##,
            r##"empty-base:3: "#Teapot" <#Teapot>"##,
            r##"empty-ontology-iri:2: "" <>"##,
            r##"facet:3: "#minInclusive" <#minInclusive>"##,
            r##"ontology-iri:2: "ontology" <ontology>"##,
            r##"relative-base:3: "#Teapot" <sub#Teapot>"##,
            r##"relative-version-iri:2: "/1.0" </1.0>"##,
            r##"spaces-after:3: "/Teapot " <http://example.com/shop/Teapot >"##,
            r##"spaces-before:3: " /Teapot" <http://example.com/shop /Teapot>"##,
            r##"spaces-in-base:3: "/Teapot" < http://example.com/shop /Teapot>"##,
            r##"spaces-in-datatype:3: " /type " <http://example.com/shop /type >"##,
            r##"spaces-in-used-prefix:4: "up:Teapot" <http://example.com/shop /terms#Teapot>"##
        ]
    );
}

#[tokio::test]
async fn relative_iris_under_two_bases_are_refused() {
    let mut found = Vec::new();
    for (name, document) in TWO_BASES {
        match read_as_owl_api(document).await {
            Err((Error::TwoBases(bases), line)) => {
                let (first, second) = (&bases.first, &bases.second);
                let first_line = bases.first_position.line();
                found.push(format!("{name}: {first} {first_line}, {second} {line}"));
            }
            other => panic!("{name}: {other:?}"),
        }
        read(document, config(), RelativeIris::W3c).await.unwrap();
    }
    assert_eq!(
        found,
        [
            "after-base-of-prefix: http://example.com/a 3, http://example.com/shop 4",
            "after-own-base: http://example.com/a 4, http://example.com/shop 5",
            "nested-base: http://example.com/a 3, http://example.com/b 4",
            "own-base-of-names: http://example.com/shop 3, http://example.com/a 4",
            "own-base-of-prefix: http://example.com/a 3, http://example.com/shop 4",
            "prefix-two-bases: http://example.com/shop 3, http://example.com/a 4"
        ]
    );
}

#[tokio::test]
async fn an_entity_with_a_base_of_its_own_is_refused() {
    for (name, document) in OWN_BASE {
        match read_as_owl_api(document).await {
            Err((Error::EntityBase { .. }, _)) => {}
            other => panic!("{name}: {other:?}"),
        }
        read(document, config(), RelativeIris::W3c).await.unwrap();
        for (_, results) in VERSIONS {
            assert!(section(results, name)[0].starts_with("ERROR"), "{name}");
        }
    }
}

/// The choice is only about relative IRIs. What the OWL API refuses for another
/// reason is read as always.
#[tokio::test]
async fn a_document_without_relative_iris_is_always_read() {
    for (name, document) in AS_THE_W3C {
        for (_, results) in VERSIONS {
            assert!(section(results, name)[0].starts_with("ERROR"), "{name}");
        }
        assert_eq!(
            read_as_owl_api(document).await.unwrap(),
            read(document, config(), RelativeIris::W3c).await.unwrap(),
            "{name}"
        );
    }
}

#[tokio::test]
async fn the_messages_say_what_is_wrong_and_where() {
    let find = |name: &str| {
        let lists = [&INVALID[..], &TWO_BASES[..], &OWN_BASE[..]].concat();
        lists.into_iter().find(|(it, _)| *it == name).unwrap().1
    };
    for (name, expected) in [
        (
            "relative-version-iri",
            "the OWL API reads \"/1.0\" as </1.0>, which is not a valid absolute IRI",
        ),
        (
            "nested-base",
            "relative IRIs have two bases, <http://example.com/a> on line 3 and \
             <http://example.com/b> on line 4; the OWL API reads an IRI that it has seen before \
             with the base that it had there",
        ),
        (
            "own-base-of-entity",
            "the OWL API cannot read the relative IRI \"/Teapot\" in an element for an entity \
             that has its own xml:base; put the xml:base on an element around it, or write the \
             full IRI",
        ),
    ] {
        let (error, _) = read_as_owl_api(find(name)).await.unwrap_err();
        assert_eq!(error.to_string(), expected);
    }
}

/// The event of a relative prefix has what its names start with.
#[tokio::test]
async fn a_prefix_has_the_namespace_of_its_names() {
    let (_, document) = READ.into_iter().find(|(it, _)| *it == "prefix").unwrap();
    let events = read_as_owl_api(document).await.unwrap();
    let prefixes = events.iter().filter_map(|event| match event {
        OntologyEvent::Prefix { name, iri } => Some((name.as_str(), iri.as_str())),
        _ => None,
    });
    assert_eq!(
        prefixes.collect::<Vec<_>>(),
        [
            ("ex", "http://example.com/shop/terms#"),
            ("up", "http://example.com/shop//terms#")
        ]
    );
}

/// The receiver gets both readings, whichever one the events have, and in either
/// order of the two methods.
#[tokio::test]
async fn the_readings_are_reported_with_each_choice() {
    for (reading, class) in [
        (RelativeIris::W3c, "http://example.com/Teapot"),
        (RelativeIris::OwlApi, "http://example.com/shop/Teapot"),
    ] {
        for is_first in [true, false] {
            let found = Arc::new(Mutex::new(Vec::new()));
            let sink = Arc::clone(&found);
            let receiver = move |readings| {
                sink.lock().unwrap().push(readings);
                ControlFlow::Continue(())
            };
            let reader = OwlXmlReader::new(SMALL.as_bytes(), config());
            let mut reader = if is_first {
                reader
                    .with_relative_iris(reading)
                    .with_owl_api_readings(receiver)
            } else {
                reader
                    .with_owl_api_readings(receiver)
                    .with_relative_iris(reading)
            };
            let mut classes = Vec::new();
            while let Some(event) = reader.next_event().await.unwrap() {
                if matches!(event, OntologyEvent::Axiom(_)) {
                    classes.extend(iris(&event).await);
                }
            }
            assert_eq!(classes, [class]);
            let found = found.lock().unwrap();
            let [readings] = found.as_slice() else {
                panic!("{found:?}");
            };
            assert_eq!(readings.written, "/Teapot");
            assert_eq!(readings.resolved.as_str(), "http://example.com/Teapot");
            assert_eq!(readings.owl_api, "http://example.com/shop/Teapot");
            assert_eq!(readings.position.line().get(), 2);
        }
    }
}

/// The base is long, and the IRI of the recommendation does not have it. The
/// text of an axiom is counted as it is in the events.
#[tokio::test]
async fn a_long_base_counts_for_the_limit_of_an_axiom() {
    let base = "a".repeat(10_000);
    let classes = "<Class IRI=\"/A\"/>".repeat(100);
    let document = SMALL.replace("/shop", &format!("/{base}")).replace(
        "<Declaration><Class IRI=\"/Teapot\"/></Declaration>",
        &format!("<DisjointClasses>{classes}</DisjointClasses>"),
    );
    let config = config().with_axiom_text_limit(size(100_000));
    let events = read(&document, config.clone(), RelativeIris::W3c).await;
    assert_eq!(events.unwrap().len(), 2);
    let (error, _) = read(&document, config, RelativeIris::OwlApi)
        .await
        .unwrap_err();
    assert!(matches!(error, Error::AxiomTextLimit { limit: 100_000 }));
}

#[test]
fn the_default_is_the_recommendation() {
    assert_eq!(RelativeIris::default(), RelativeIris::W3c);
}
