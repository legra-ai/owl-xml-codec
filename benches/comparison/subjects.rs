use std::{io::Cursor, num::NonZeroUsize};

use horned_owl::{
    io::{ParserConfiguration, StreamComponent, owx},
    model::{AnnotatedComponent, HigherKinded, RcAnnotatedComponent, RcStr},
    ontology::component_mapped::ComponentMappedOntology,
};
use iri_rfc3987::Iri;
use owl_xml_codec::{Config, OntologyEvent, OwlXmlReader, OwlXmlWriter, WriteLimits};
use tokio::runtime::Runtime;

use crate::corpus::Corpus;

type HornedOntology = ComponentMappedOntology<RcStr, RcAnnotatedComponent>;
type HornedPrefixes = horned_owl::curie::PrefixMapping;

/// One measured operation.
#[derive(Clone, Copy)]
pub enum Subject {
    OwlXmlCodecRead,
    OwlXmlCodecReadCollect,
    HornedOwlStreamRead,
    HornedOwlRead,
    OwlXmlCodecWrite,
    HornedOwlWrite,
}

/// The parsed input a writer starts from, prepared outside the measurement.
pub enum Input {
    Text,
    Events(Vec<OntologyEvent>),
    Ontology(Box<(HornedOntology, HornedPrefixes)>),
}

impl Subject {
    pub const ALL: [Self; 6] = [
        Self::OwlXmlCodecRead,
        Self::OwlXmlCodecReadCollect,
        Self::HornedOwlStreamRead,
        Self::HornedOwlRead,
        Self::OwlXmlCodecWrite,
        Self::HornedOwlWrite,
    ];

    /// The subject chosen by its index in `ALL` through `BENCH_SUBJECT`.
    pub fn from_env() -> Option<Self> {
        let index: usize = std::env::var("BENCH_SUBJECT").ok()?.parse().ok()?;
        Self::ALL.get(index).copied()
    }

    /// The group of comparable subjects.
    pub fn operation(self) -> &'static str {
        match self {
            Self::OwlXmlCodecWrite | Self::HornedOwlWrite => "write",
            _ => "read",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::OwlXmlCodecRead => "owl-xml-codec",
            Self::OwlXmlCodecReadCollect => "owl-xml-codec+Vec",
            Self::HornedOwlStreamRead => "horned-owl-owx-stream",
            Self::HornedOwlRead => "horned-owl-owx",
            Self::OwlXmlCodecWrite => "owl-xml-codec",
            Self::HornedOwlWrite => "horned-owl-owx",
        }
    }

    pub fn side(self) -> &'static str {
        match self {
            Self::OwlXmlCodecRead | Self::OwlXmlCodecReadCollect | Self::OwlXmlCodecWrite => "ours",
            _ => "competitor",
        }
    }

    pub fn prepare(self, corpus: &Corpus) -> Input {
        match self {
            Self::OwlXmlCodecWrite => Input::Events(Codec::new().events(corpus)),
            Self::HornedOwlWrite => Input::Ontology(Box::new(Horned::read(corpus))),
            _ => Input::Text,
        }
    }

    /// Run once and return the number of axioms or output bytes. Readers
    /// must report every axiom of the corpus.
    pub fn execute(self, input: &Input, corpus: &Corpus) -> usize {
        let result = match (self, input) {
            (Self::OwlXmlCodecRead, _) => Codec::new().count(corpus),
            (Self::OwlXmlCodecReadCollect, _) => Codec::axioms(&Codec::new().events(corpus)),
            (Self::HornedOwlStreamRead, _) => Horned::stream_count(corpus),
            (Self::HornedOwlRead, _) => Horned::axioms(&Horned::read(corpus).0),
            (Self::OwlXmlCodecWrite, Input::Events(events)) => Codec::new().write(events),
            (Self::HornedOwlWrite, Input::Ontology(read)) => Horned::write(&read.0, &read.1),
            _ => unreachable!("prepare supplies the matching input"),
        };
        if self.operation() == "read" {
            assert_eq!(result, corpus.axioms(), "{} read every axiom", self.name());
        }
        result
    }

    /// Run once without a prepared input.
    pub fn run(self, corpus: &Corpus) -> usize {
        self.execute(&self.prepare(corpus), corpus)
    }
}

/// owl-xml-codec, driven through its async API on a current-thread runtime.
struct Codec {
    runtime: Runtime,
}

impl Codec {
    fn new() -> Self {
        Self {
            runtime: tokio::runtime::Builder::new_current_thread()
                .build()
                .expect("current-thread runtime"),
        }
    }

    fn reader(text: &str) -> OwlXmlReader<&[u8]> {
        let base = Iri::parse_owned("http://example.org/bench".to_owned()).expect("base IRI");
        let bound = NonZeroUsize::new(usize::MAX).expect("nonzero bound");
        OwlXmlReader::new(text.as_bytes(), Config::new(base, bound))
    }

    fn axioms(events: &[OntologyEvent]) -> usize {
        events
            .iter()
            .filter(|event| matches!(event, OntologyEvent::Axiom(_)))
            .count()
    }

    fn count(&self, corpus: &Corpus) -> usize {
        self.runtime.block_on(async {
            let mut reader = Self::reader(corpus.text());
            let mut axioms = 0;
            while let Some(event) = reader.next_event().await.expect("corpus reads") {
                axioms += usize::from(matches!(event, OntologyEvent::Axiom(_)));
            }
            axioms
        })
    }

    fn events(&self, corpus: &Corpus) -> Vec<OntologyEvent> {
        self.runtime.block_on(async {
            let mut reader = Self::reader(corpus.text());
            let mut events = Vec::new();
            while let Some(event) = reader.next_event().await.expect("corpus reads") {
                events.push(event);
            }
            events
        })
    }

    fn write(&self, events: &[OntologyEvent]) -> usize {
        self.runtime.block_on(async {
            let limits = WriteLimits {
                event_bytes: NonZeroUsize::new(1 << 16).expect("nonzero bound"),
                prefixes: 16,
            };
            let mut writer = OwlXmlWriter::new(Vec::new(), limits);
            for event in events {
                writer.write_event(event).await.expect("corpus writes");
            }
            writer.finish().await.expect("complete document");
            writer.into_inner().len()
        })
    }
}

/// horned-owl's OWL/XML (`owx`) reader and writer.
struct Horned;

impl Horned {
    fn read(corpus: &Corpus) -> (HornedOntology, HornedPrefixes) {
        owx::reader::read(
            &mut Cursor::new(corpus.text()),
            ParserConfiguration::default(),
        )
        .expect("horned-owl reads the corpus")
    }

    fn stream_count(corpus: &Corpus) -> usize {
        let config: ParserConfiguration<RcStr> = ParserConfiguration::default();
        owx::reader::read_to_stream(Cursor::new(corpus.text()), config)
            .map(|item| item.expect("horned-owl streams the corpus"))
            .filter(|item: &StreamComponent<AnnotatedComponent<RcStr>>| {
                matches!(item, StreamComponent::Component(c) if c.component.is_axiom())
            })
            .count()
    }

    fn axioms(ontology: &HornedOntology) -> usize {
        ontology
            .i()
            .into_iter()
            .filter(|component| component.component.is_axiom())
            .count()
    }

    fn write(ontology: &HornedOntology, prefixes: &HornedPrefixes) -> usize {
        owx::writer::write(Vec::new(), ontology, Some(prefixes))
            .expect("horned-owl writes the corpus")
            .len()
    }
}
