//! Axioms that are too long for a line are opened by fixed rules.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use owl_xml_codec::{
    Comment, Config, DocumentPosition, EventComments, OntologyEvent, OwlXmlReader, OwlXmlWriter,
    WriteError, WriteLimits,
};

/// The header of the documents here, as the writer has it.
const TOP: &str = r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#">
<Prefix name="ex" IRI="https://example.com/shop#"/>
<Prefix name="skos" IRI="http://www.w3.org/2004/02/skos/core#"/>
<Prefix name="dcterms" IRI="http://purl.org/dc/terms/"/>
"#;

const PRIMER: &str = include_str!("w3c/primer-section-13.owl.xml");

fn size(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}

async fn events(document: &str) -> Vec<OntologyEvent> {
    let base = Iri::parse_owned("urn:base".to_owned()).unwrap();
    let config = Config::new(base, size(1 << 26))
        .with_structure_limits(size(256), size(1 << 20))
        .with_axiom_text_limit(size(1 << 26))
        .with_blank_node_scope(Iri::parse_owned("urn:scope".to_owned()).unwrap());
    let mut reader = OwlXmlReader::new(document.as_bytes(), config);
    let mut events = Vec::new();
    while let Some(event) = reader.next_event().await.unwrap() {
        events.push(event);
    }
    events
}

fn writer(width: Option<usize>, event_bytes: usize) -> OwlXmlWriter<Vec<u8>> {
    let limits = WriteLimits {
        event_bytes: size(event_bytes),
        prefixes: 16,
    };
    let writer = OwlXmlWriter::new(Vec::new(), limits).with_depth_limit(size(256));
    match width {
        Some(width) => writer.with_line_width(size(width)),
        None => writer,
    }
}

async fn try_write(
    events: &[OntologyEvent],
    width: Option<usize>,
    event_bytes: usize,
) -> Result<String, WriteError> {
    let mut writer = writer(width, event_bytes);
    for event in events {
        writer.write_event(event).await?;
    }
    writer.finish().await?;
    Ok(String::from_utf8(writer.into_inner()).unwrap())
}

async fn write(events: &[OntologyEvent], width: Option<usize>) -> String {
    try_write(events, width, 1 << 26).await.unwrap()
}

/// The members of the ontology as the writer has them with a line width.
fn indented(members: &str) -> String {
    let lines = members.lines().map(|line| format!("    {line}\n"));
    lines.collect()
}

/// The axioms of `body` in lines of at most `width` characters. They read back
/// the same, and writing them again changes nothing.
async fn opened(body: &str, width: usize) -> String {
    let source = events(&format!("{TOP}{body}</Ontology>\n")).await;
    let text = write(&source, Some(width)).await;
    let again = events(&text).await;
    assert_eq!(again, source, "{text}");
    assert_eq!(write(&again, Some(width)).await, text);
    // On one line it is what it was.
    let line = write(&source, None).await;
    assert_eq!(write(&again, None).await, line);
    let (header, prefixes) = TOP.split_once('\n').unwrap();
    let top = format!("{header}\n{}", indented(prefixes));
    let body = text.strip_prefix(&top).unwrap();
    body.strip_suffix("</Ontology>\n").unwrap().to_owned()
}

#[tokio::test]
async fn a_nested_axiom_is_opened_where_it_does_not_fit() {
    let axiom = r#"    <SubClassOf>
        <Class abbreviatedIRI="ex:Teapot"/>
        <ObjectIntersectionOf>
            <Class abbreviatedIRI="ex:Pot"/>
            <ObjectSomeValuesFrom>
                <ObjectProperty abbreviatedIRI="ex:madeOf"/>
                <Class abbreviatedIRI="ex:Clay"/>
            </ObjectSomeValuesFrom>
            <ObjectExactCardinality cardinality="1">
                <ObjectInverseOf><ObjectProperty abbreviatedIRI="ex:isPartOf"/></ObjectInverseOf>
                <ObjectUnionOf><Class abbreviatedIRI="ex:Lid"/><Class abbreviatedIRI="ex:Cork"/></ObjectUnionOf>
            </ObjectExactCardinality>
        </ObjectIntersectionOf>
    </SubClassOf>
    <SubClassOf><Class abbreviatedIRI="ex:Teapot"/><Class abbreviatedIRI="ex:Pot"/></SubClassOf>
"#;
    assert_eq!(opened(axiom, 120).await, axiom);
}

#[tokio::test]
async fn annotations_are_opened_too() {
    let axioms = r#"    <SubClassOf>
        <Annotation>
            <Annotation>
                <AnnotationProperty abbreviatedIRI="dcterms:creator"/>
                <Literal xml:lang="en">The shop on the corner</Literal>
            </Annotation>
            <AnnotationProperty abbreviatedIRI="skos:note"/>
            <Literal xml:lang="en">Agreed on 3 March.</Literal>
        </Annotation>
        <Annotation><AnnotationProperty abbreviatedIRI="ex:source"/><IRI>https://example.com/rules</IRI></Annotation>
        <Class abbreviatedIRI="ex:Teapot"/>
        <Class abbreviatedIRI="ex:Pot"/>
    </SubClassOf>
"#;
    assert_eq!(opened(axioms, 120).await, axioms);
}

#[tokio::test]
async fn a_long_text_stays_on_its_line() {
    let axioms = r#"    <AnnotationAssertion>
        <AnnotationProperty abbreviatedIRI="skos:definition"/>
        <AbbreviatedIRI>ex:Teapot</AbbreviatedIRI>
        <Literal xml:lang="en">A pot with a spout, a lid and a handle, in which tea is brewed and from which it is poured into cups.</Literal>
    </AnnotationAssertion>
"#;
    assert_eq!(opened(axioms, 120).await, axioms);
}

#[tokio::test]
async fn an_ontology_annotation_is_opened_and_an_import_is_not() {
    let source = events(r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><Prefix name="ex" IRI="urn:e:"/><Import>urn:other</Import><Annotation><AnnotationProperty IRI="urn:e:p"/><IRI>urn:x</IRI></Annotation></Ontology>"#).await;
    let expected = r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#">
    <Prefix name="ex" IRI="urn:e:"/>
    <Import>urn:other</Import>
    <Annotation>
        <AnnotationProperty abbreviatedIRI="ex:p"/>
        <IRI>urn:x</IRI>
    </Annotation>
</Ontology>
"#;
    assert_eq!(write(&source, Some(10)).await, expected);
}

#[tokio::test]
async fn the_limit_is_exact_and_counts_characters() {
    let property = "<AnnotationProperty abbreviatedIRI=\"ex:p\"/>";
    let subject = "<IRI>urn:a</IRI>";
    let value = |text: &str| format!("<Literal xml:lang=\"en\">{text}</Literal>");
    let axiom = |text: &str| {
        let value = value(text);
        format!("    <AnnotationAssertion>{property}{subject}{value}</AnnotationAssertion>\n")
    };
    let width = 160;
    let length = width - axiom("").trim_end().len();
    // Most of these take several bytes.
    for letter in ["x", "é", "茶", "🫖"] {
        let fits = axiom(&letter.repeat(length));
        assert_eq!(fits.trim_end().chars().count(), width, "{letter}");
        assert_eq!(opened(&fits, width).await, fits);
        let text = letter.repeat(length + 1);
        let parts = [property, subject, &value(&text)].join("\n        ");
        let expected =
            format!("    <AnnotationAssertion>\n        {parts}\n    </AnnotationAssertion>\n");
        assert_eq!(opened(&axiom(&text), width).await, expected);
    }
}

#[tokio::test]
async fn exactly_120_characters_fit() {
    let class = |name: &str| format!("<Class abbreviatedIRI=\"ex:{name}\"/>");
    let axiom = |name: &str| {
        format!(
            "    <SubClassOf>{}{}</SubClassOf>\n",
            class("A"),
            class(name)
        )
    };
    let length = 120 - axiom("").trim_end().len();
    for letter in ["x", "é", "茶"] {
        let fits = axiom(&letter.repeat(length));
        assert_eq!(fits.trim_end().chars().count(), 120, "{letter}");
        assert_eq!(opened(&fits, 120).await, fits);
        let name = letter.repeat(length + 1);
        let (one, other) = (class("A"), class(&name));
        let expected =
            format!("    <SubClassOf>\n        {one}\n        {other}\n    </SubClassOf>\n");
        assert_eq!(opened(&axiom(&name), 120).await, expected);
    }
}

#[tokio::test]
async fn the_indentation_counts() {
    let (a, b, c) = (
        r#"<Class abbreviatedIRI="ex:A"/>"#,
        r#"<Class abbreviatedIRI="ex:B"/>"#,
        r#"<Class abbreviatedIRI="ex:C"/>"#,
    );
    let union = format!("<ObjectUnionOf>{b}{c}</ObjectUnionOf>");
    let axiom = format!("<SubClassOf>{a}{union}</SubClassOf>\n");
    let fits = indented(&format!(
        "<SubClassOf>\n    {a}\n    {union}\n</SubClassOf>\n"
    ));
    let width = union.len() + 8;
    assert_eq!(opened(&axiom, width).await, fits);
    let narrow = indented(&format!(
        "<SubClassOf>
    {a}
    <ObjectUnionOf>
        {b}
        {c}
    </ObjectUnionOf>
</SubClassOf>
"
    ));
    assert_eq!(opened(&axiom, width - 1).await, narrow);
}

#[tokio::test]
async fn a_text_is_never_changed() {
    let class = "<Class abbreviatedIRI=\"ex:A\"/>";
    let property = "<DataProperty abbreviatedIRI=\"ex:p\"/>";
    let text = "<Literal xml:lang=\"en\">  a &lt;b/&gt;\n\n\t&quot;c&#13;\n </Literal>";
    let empty = "<Literal xml:lang=\"en\"></Literal>";
    let space = "<Literal xml:lang=\"en\">\n  </Literal>";
    let axiom = |text: &str| {
        format!(
            "    <SubClassOf>{class}<DataHasValue>{property}{text}</DataHasValue></SubClassOf>\n"
        )
    };
    // Without the line breaks they would all fit.
    let split = |text: &str| {
        format!(
            "    <SubClassOf>
        {class}
        <DataHasValue>
            {property}
            {text}
        </DataHasValue>
    </SubClassOf>
"
        )
    };
    let source = [axiom(text), axiom(empty), axiom(space)].concat();
    let expected = [split(text), axiom(empty), split(space)].concat();
    assert_eq!(opened(&source, 1000).await, expected);
}

/// What the primer does not have.
const OTHERS: &str = r#"<SubObjectPropertyOf><ObjectPropertyChain><ObjectProperty abbreviatedIRI="ex:p"/><ObjectInverseOf><ObjectProperty abbreviatedIRI="ex:q"/></ObjectInverseOf></ObjectPropertyChain><ObjectProperty abbreviatedIRI="ex:r"/></SubObjectPropertyOf>
<DataPropertyRange><DataProperty abbreviatedIRI="ex:p"/><DatatypeRestriction><Datatype abbreviatedIRI="ex:d"/><FacetRestriction facet="http://www.w3.org/2001/XMLSchema#minInclusive"><Literal datatypeIRI="http://www.w3.org/2001/XMLSchema#integer">1</Literal></FacetRestriction></DatatypeRestriction></DataPropertyRange>
<ObjectPropertyAssertion><Annotation><AnnotationProperty abbreviatedIRI="ex:n"/><IRI>urn:a</IRI></Annotation><ObjectInverseOf><ObjectProperty abbreviatedIRI="ex:p"/></ObjectInverseOf><AnonymousIndividual nodeID="x"/><NamedIndividual abbreviatedIRI="ex:i"/></ObjectPropertyAssertion>
"#;

#[tokio::test]
async fn what_belongs_together_is_not_divided() {
    let expected = r#"<SubObjectPropertyOf>
    <ObjectPropertyChain>
        <ObjectProperty abbreviatedIRI="ex:p"/>
        <ObjectInverseOf><ObjectProperty abbreviatedIRI="ex:q"/></ObjectInverseOf>
    </ObjectPropertyChain>
    <ObjectProperty abbreviatedIRI="ex:r"/>
</SubObjectPropertyOf>
<DataPropertyRange>
    <DataProperty abbreviatedIRI="ex:p"/>
    <DatatypeRestriction>
        <Datatype abbreviatedIRI="ex:d"/>
        <FacetRestriction facet="http://www.w3.org/2001/XMLSchema#minInclusive"><Literal datatypeIRI="http://www.w3.org/2001/XMLSchema#integer">1</Literal></FacetRestriction>
    </DatatypeRestriction>
</DataPropertyRange>
<ObjectPropertyAssertion>
    <Annotation>
        <AnnotationProperty abbreviatedIRI="ex:n"/>
        <IRI>urn:a</IRI>
    </Annotation>
    <ObjectInverseOf><ObjectProperty abbreviatedIRI="ex:p"/></ObjectInverseOf>
    <AnonymousIndividual nodeID="x"/>
    <NamedIndividual abbreviatedIRI="ex:i"/>
</ObjectPropertyAssertion>
"#;
    assert_eq!(opened(OTHERS, 10).await, indented(expected));
}

#[tokio::test]
async fn every_construct_reads_back_in_every_width() {
    for document in [PRIMER, &format!("{TOP}{OTHERS}</Ontology>")] {
        let source = events(document).await;
        let line = write(&source, None).await;
        for width in (1..400).step_by(3) {
            let text = write(&source, Some(width)).await;
            let again = events(&text).await;
            assert_eq!(again, source, "{width}: {text}");
            assert_eq!(write(&again, Some(width)).await, text);
            assert_eq!(write(&again, None).await, line);
        }
    }
}

#[tokio::test]
async fn deep_and_wide_axioms_are_opened() {
    let depth = 120;
    let class = "<Class abbreviatedIRI=\"ex:A\"/>";
    let deep = format!(
        "<SubClassOf>{class}{}{class}{}</SubClassOf>\n",
        "<ObjectComplementOf>".repeat(depth),
        "</ObjectComplementOf>".repeat(depth)
    );
    let text = opened(&deep, 120).await;
    assert!(text.contains(&format!("\n{}{class}\n", " ".repeat(4 * (depth + 2)))));

    // Text is compared here: comparing so many operands is slow.
    let classes = (0..20_000).map(|index| format!("<Class abbreviatedIRI=\"ex:C{index}\"/>"));
    let classes = classes.collect::<Vec<_>>();
    let line = classes.concat();
    let line = format!("{TOP}<DisjointClasses>{line}</DisjointClasses>\n</Ontology>\n");
    let text = write(&events(&line).await, Some(120)).await;
    let list = classes.join("\n        ");
    let end =
        format!("\n    <DisjointClasses>\n        {list}\n    </DisjointClasses>\n</Ontology>\n");
    assert!(text.ends_with(&end));
    assert!(write(&events(&text).await, None).await == line);
}

#[tokio::test]
async fn the_spaces_count_for_the_event_limit() {
    let class = "<Class IRI=\"urn:some:long:name:of:a:class\"/>";
    let line = format!("<SubClassOf>{class}{class}</SubClassOf>\n");
    let text = indented(&format!(
        "<SubClassOf>\n    {class}\n    {class}\n</SubClassOf>\n"
    ));
    let header = "<Ontology xmlns=\"http://www.w3.org/2002/07/owl#\">\n";
    let source = events(&format!("{header}{line}</Ontology>")).await;
    let limit = text.len();
    let written = try_write(&source, Some(50), limit).await.unwrap();
    assert_eq!(written, format!("{header}{text}</Ontology>\n"));
    let error = try_write(&source, Some(50), limit - 1).await;
    assert!(matches!(error, Err(WriteError::EventLimit { limit: named }) if named == limit - 1));
    // On one line it fits.
    try_write(&source, None, limit - 1).await.unwrap();
}

#[tokio::test]
async fn comments_are_indented_and_do_not_count() {
    let comment = |text: &str| [Comment::new(text.into(), DocumentPosition::START, false)];
    let class = "<Class abbreviatedIRI=\"ex:A\"/>";
    let axiom = format!("<SubClassOf>{class}{class}</SubClassOf>");
    let source = events(&format!("{TOP}{axiom}{axiom}</Ontology>")).await;
    let mut writer = writer(Some(4 + axiom.len()), 1 << 16);
    writer.write_comments(&comment(" start ")).await.unwrap();
    for event in &source {
        let both = EventComments {
            above: &comment(" one\n\n   more "),
            beside: &comment(" beside\nit "),
        };
        writer.write_commented(event, both).await.unwrap();
    }
    writer.write_comments(&comment(" last ")).await.unwrap();
    writer.finish().await.unwrap();
    writer.write_comments(&comment(" end ")).await.unwrap();
    let text = String::from_utf8(writer.into_inner()).unwrap();

    let header = "<!-- start -->\n\n<!-- one\n\n   more -->\n<Ontology ";
    assert!(text.starts_with(header), "{text}");
    let member = format!("    <!-- one\n\n       more -->\n    {axiom} <!-- beside\n    it -->\n");
    let end = "    <!-- last -->\n</Ontology>\n<!-- end -->\n";
    assert!(text.ends_with(&format!("{member}{member}{end}")), "{text}");

    // The comments come back without the indentation.
    let base = Iri::parse_owned("urn:base".to_owned()).unwrap();
    let config = Config::new(base, size(1 << 20));
    let mut reader = OwlXmlReader::new(text.as_bytes(), config).with_comments(size(1 << 20));
    let mut comments = Vec::new();
    while reader.next_event().await.unwrap().is_some() {
        comments.extend(reader.take_comments());
    }
    comments.extend(reader.take_comments());
    let texts = comments.iter().map(|(_, comment)| comment.text());
    let texts = texts.collect::<Vec<_>>();
    let mut expected = vec![" start "];
    for _ in &source {
        expected.extend([" one\n\n   more ", " beside\nit "]);
    }
    expected.extend([" last ", " end "]);
    assert_eq!(texts, expected);
}
