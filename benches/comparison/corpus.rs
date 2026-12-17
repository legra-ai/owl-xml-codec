use std::fmt::Write;

/// A generated OWL/XML ontology that every compared reader accepts.
pub struct Corpus {
    classes: usize,
    text: String,
}

impl Corpus {
    const DEFAULT_CLASSES: usize = 20_000;
    /// The size used when `cargo test --all-targets` runs the benchmark
    /// without `--bench`, as a smoke test.
    const SMOKE_CLASSES: usize = 50;
    const OBJECT_PROPERTIES: usize = 32;
    const DATA_PROPERTIES: usize = 16;
    /// Axioms emitted per generated class by [`Corpus::class`].
    const AXIOMS_PER_CLASS: usize = 9;
    /// Axioms emitted per generated property by [`Corpus::properties`].
    const AXIOMS_PER_OBJECT_PROPERTY: usize = 2;
    const AXIOMS_PER_DATA_PROPERTY: usize = 2;

    pub fn from_env() -> Self {
        let classes = std::env::var("BENCH_CLASSES")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(if std::env::args().any(|arg| arg == "--bench") {
                Self::DEFAULT_CLASSES
            } else {
                Self::SMOKE_CLASSES
            });
        Self::generate(classes)
    }

    pub fn generate(classes: usize) -> Self {
        let mut text = String::with_capacity(classes * 2400);
        text.push_str(
            "<?xml version=\"1.0\"?>\n\
             <Ontology xmlns=\"http://www.w3.org/2002/07/owl#\" \
             ontologyIRI=\"http://example.org/bench\">\n\
             <Prefix name=\"ex\" IRI=\"http://example.org/bench#\"/>\n\
             <Prefix name=\"rdfs\" IRI=\"http://www.w3.org/2000/01/rdf-schema#\"/>\n\
             <Prefix name=\"xsd\" IRI=\"http://www.w3.org/2001/XMLSchema#\"/>\n\
             <Declaration><AnnotationProperty abbreviatedIRI=\"rdfs:label\"/></Declaration>\n",
        );
        Self::properties(&mut text);
        for class in 0..classes {
            Self::class(&mut text, class, classes);
        }
        text.push_str("</Ontology>\n");
        Self { classes, text }
    }

    fn properties(text: &mut String) {
        for p in 0..Self::OBJECT_PROPERTIES {
            writeln!(
                text,
                "<Declaration><ObjectProperty abbreviatedIRI=\"ex:p{p}\"/></Declaration>\n\
                 <ObjectPropertyDomain><ObjectProperty abbreviatedIRI=\"ex:p{p}\"/>\
                 <Class abbreviatedIRI=\"ex:C0\"/></ObjectPropertyDomain>"
            )
            .unwrap();
        }
        for d in 0..Self::DATA_PROPERTIES {
            writeln!(
                text,
                "<Declaration><DataProperty abbreviatedIRI=\"ex:d{d}\"/></Declaration>\n\
                 <DataPropertyRange><DataProperty abbreviatedIRI=\"ex:d{d}\"/>\
                 <Datatype abbreviatedIRI=\"xsd:integer\"/></DataPropertyRange>"
            )
            .unwrap();
        }
    }

    fn class(text: &mut String, class: usize, classes: usize) {
        let parent = class / 2;
        let p = class % Self::OBJECT_PROPERTIES;
        let d = class % Self::DATA_PROPERTIES;
        let filler = (class * 7 + 3) % classes;
        let sibling = (class + 1) % classes;
        writeln!(
            text,
            "<Declaration><Class abbreviatedIRI=\"ex:C{class}\"/></Declaration>\n\
             <Declaration><NamedIndividual abbreviatedIRI=\"ex:i{class}\"/></Declaration>\n\
             <AnnotationAssertion><AnnotationProperty abbreviatedIRI=\"rdfs:label\"/>\
             <AbbreviatedIRI>ex:C{class}</AbbreviatedIRI>\
             <Literal xml:lang=\"en\">Class {class} &amp; co</Literal></AnnotationAssertion>\n\
             <SubClassOf><Class abbreviatedIRI=\"ex:C{class}\"/>\
             <ObjectSomeValuesFrom><ObjectProperty abbreviatedIRI=\"ex:p{p}\"/>\
             <Class abbreviatedIRI=\"ex:C{filler}\"/></ObjectSomeValuesFrom></SubClassOf>\n\
             <SubClassOf><Class abbreviatedIRI=\"ex:C{class}\"/>\
             <ObjectAllValuesFrom><ObjectProperty abbreviatedIRI=\"ex:p{p}\"/>\
             <ObjectUnionOf><Class abbreviatedIRI=\"ex:C{sibling}\"/>\
             <Class abbreviatedIRI=\"ex:C{parent}\"/></ObjectUnionOf>\
             </ObjectAllValuesFrom></SubClassOf>\n\
             <SubClassOf><Class abbreviatedIRI=\"ex:C{class}\"/>\
             <DataSomeValuesFrom><DataProperty abbreviatedIRI=\"ex:d{d}\"/>\
             <Datatype abbreviatedIRI=\"xsd:integer\"/></DataSomeValuesFrom></SubClassOf>\n\
             <ClassAssertion><Class abbreviatedIRI=\"ex:C{class}\"/>\
             <NamedIndividual abbreviatedIRI=\"ex:i{class}\"/></ClassAssertion>\n\
             <ObjectPropertyAssertion><ObjectProperty abbreviatedIRI=\"ex:p{p}\"/>\
             <NamedIndividual abbreviatedIRI=\"ex:i{class}\"/>\
             <NamedIndividual abbreviatedIRI=\"ex:i{sibling}\"/></ObjectPropertyAssertion>\n\
             <DataPropertyAssertion><DataProperty abbreviatedIRI=\"ex:d{d}\"/>\
             <NamedIndividual abbreviatedIRI=\"ex:i{class}\"/>\
             <Literal datatypeIRI=\"http://www.w3.org/2001/XMLSchema#integer\">{class}</Literal>\
             </DataPropertyAssertion>"
        )
        .unwrap();
    }

    pub fn classes(&self) -> usize {
        self.classes
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// The number of distinct axioms the corpus holds, which every reader
    /// must report.
    pub fn axioms(&self) -> usize {
        1 + self.classes * Self::AXIOMS_PER_CLASS
            + Self::OBJECT_PROPERTIES * Self::AXIOMS_PER_OBJECT_PROPERTY
            + Self::DATA_PROPERTIES * Self::AXIOMS_PER_DATA_PROPERTY
    }
}
