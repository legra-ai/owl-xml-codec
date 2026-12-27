//! Comments and processing instructions are counted, and comments are kept
//! with what they belong to on request.

mod common;

use std::num::NonZeroUsize;

use common::pieces::Pieces;
use iri_rfc3987::Iri;
use owl_xml_codec::{
    Comment, CommentPlace, Config, DocumentPosition, Error, EventNumber, MemoryBudget, OwlXmlReader,
};

fn size(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}

fn config() -> Config {
    Config::new(
        Iri::parse_owned("urn:base".to_owned()).unwrap(),
        size(1 << 24),
    )
}

const fn number(event: u64) -> EventNumber {
    EventNumber::new(event)
}

/// The comments that come with each pull, the last one included.
async fn collect(
    document: &str,
    pieces: usize,
    budget: usize,
) -> Vec<Vec<(CommentPlace, Comment)>> {
    let config = config()
        .with_memory_budget(MemoryBudget::new(budget))
        .unwrap();
    let source = Pieces::new(document.as_bytes(), pieces);
    let mut reader = OwlXmlReader::new(source, config).with_comments(size(1 << 16));
    let mut seen = Vec::new();
    loop {
        let event = reader.next_event().await.unwrap();
        seen.push(reader.take_comments());
        if event.is_none() {
            return seen;
        }
    }
}

/// The place, text and detachment of all comments, however the document is
/// divided into reads.
async fn placed(document: &str) -> Vec<(CommentPlace, String, bool)> {
    let whole = collect(document, usize::MAX, 1 << 16).await;
    for pieces in [1, 7, 64] {
        assert_eq!(collect(document, pieces, 512).await, whole, "{pieces}");
    }
    let mut from = 0;
    whole
        .into_iter()
        .flatten()
        .map(|(place, comment)| {
            let at = from + document[from..].find("<!--").unwrap();
            let position = DocumentPosition::START.after(&document.as_bytes()[..at]);
            assert_eq!(comment.position(), position);
            from = at + 4;
            (place, comment.text().to_owned(), comment.is_detached())
        })
        .collect()
}

async fn places(document: &str) -> Vec<(CommentPlace, String)> {
    let all = placed(document).await;
    all.into_iter()
        .map(|(place, text, _)| (place, text))
        .collect()
}

#[tokio::test]
async fn every_comment_has_its_place() {
    use CommentPlace::{Above, Beside, End, Start, Within};
    let document = r#"<?xml version="1.0"?>
<!-- licence -->

<!-- above the root -->
<Ontology xmlns="http://www.w3.org/2002/07/owl#"> <!-- beside the header -->
    <!-- above the prefix -->
    <Prefix name="" IRI="urn:e:"/> <!-- beside the prefix --> <!-- and another -->
    <!-- above the import --> <Import>urn:<!-- within the text -->i</Import>
    <Annotation>
        <!-- within -->
        <AnnotationProperty IRI="urn:p"/><Literal>a
 </Literal> <!-- within, at the end of a line -->
    </Annotation> <!-- beside the annotation -->
    <Declaration><Class IRI="urn:c"/></Declaration><Declaration><Class IRI="urn:d"/></Declaration> <!-- beside the last -->
    <!-- after the axioms -->
</Ontology> <!-- beside the end -->
<!-- below -->
"#;
    let expected = [
        (Start, " licence "),
        (Above(number(0)), " above the root "),
        (Beside(number(0)), " beside the header "),
        (Above(number(1)), " above the prefix "),
        (Beside(number(1)), " beside the prefix "),
        (Beside(number(1)), " and another "),
        (Above(number(2)), " above the import "),
        (Within(number(2)), " within the text "),
        (Within(number(3)), " within "),
        (Within(number(3)), " within, at the end of a line "),
        (Beside(number(3)), " beside the annotation "),
        (Beside(number(5)), " beside the last "),
        (Above(number(6)), " after the axioms "),
        (End, " beside the end "),
        (End, " below "),
    ]
    .map(|(place, text)| (place, text.to_owned()));
    assert_eq!(places(document).await, expected);
    assert_eq!(places(&document.replace('\n', "\r\n")).await, expected);
}

#[tokio::test]
async fn an_ontology_without_members_has_comments() {
    use CommentPlace::{Above, End};
    let open = "<Ontology xmlns=\"http://www.w3.org/2002/07/owl#\"";
    assert_eq!(
        places(&format!("<!--a-->{open}>\n<!--b--></Ontology><!--c-->")).await,
        [(Above(number(0)), "a"), (Above(number(1)), "b"), (End, "c")]
            .map(|(place, text)| (place, text.to_owned()))
    );
    assert_eq!(
        places(&format!("\u{feff}<!--a-->{open}/><!--c-->")).await,
        [(Above(number(0)), "a"), (End, "c")].map(|(place, text)| (place, text.to_owned()))
    );
}

#[tokio::test]
async fn a_comment_of_several_lines_loses_its_indentation() {
    let document = "<Ontology xmlns=\"http://www.w3.org/2002/07/owl#\">
    <!-- one
         two
  three -->

    <!-- next -->
</Ontology>";
    for document in [document.to_owned(), document.replace('\n', "\r\n")] {
        assert_eq!(
            placed(&document).await,
            [
                (
                    CommentPlace::Above(number(1)),
                    " one\n     two\nthree ".to_owned(),
                    true
                ),
                (CommentPlace::Above(number(1)), " next ".to_owned(), false),
            ]
        );
    }
}

#[tokio::test]
async fn what_nobody_asks_for_is_counted() {
    let document = "<?xml version='1.0'?>\n<?style sheet?><!-- a -->\
        <Ontology xmlns='http://www.w3.org/2002/07/owl#'><?b?>\
        <Declaration><!-- b --><Class IRI='urn:c'/><?c?></Declaration></Ontology><!-- c -->";
    for pieces in [1, usize::MAX] {
        let source = Pieces::new(document.as_bytes(), pieces);
        let mut reader = OwlXmlReader::new(source, config());
        assert_eq!(reader.comments().first(), None);
        while reader.next_event().await.unwrap().is_some() {
            assert_eq!(reader.take_comments(), []);
        }
        assert_eq!(reader.comments().count(), 3);
        assert_eq!(reader.instructions().count(), 3);
        // The XML declaration is no processing instruction.
        let instruction = "<?xml version='1.0'?>\n";
        let first = DocumentPosition::START.after(instruction.as_bytes());
        assert_eq!(reader.instructions().first(), Some(first));
        let comment = first.after(b"<?style sheet?>");
        assert_eq!(reader.comments().first(), Some(comment));
    }
}

/// Those in a DOCTYPE are counted, and never kept.
#[tokio::test]
async fn a_doctype_has_comments_and_instructions() {
    let document = "<!-- a -->\n<!DOCTYPE Ontology [\r\n<!ENTITY é \"<!-- no -->\">\n\
        §<!-- it's --><!ENTITY f '<?no?>'>\n\n¶<?p \"?><!-- two\nlines --><?q?>]>\n\
        <Ontology xmlns='http://www.w3.org/2002/07/owl#'><?r?><!-- b --></Ontology>";
    let at = |mark: char| {
        let (before, _) = document.split_once(mark).unwrap();
        DocumentPosition::START.after(before.replace('§', "").as_bytes())
    };
    let plain = document.replace(['§', '¶'], "");
    for pieces in [1, 7, usize::MAX] {
        for kept in [false, true] {
            let source = Pieces::new(plain.as_bytes(), pieces);
            let mut reader = OwlXmlReader::new(source, config());
            if kept {
                reader = reader.with_comments(size(1 << 16));
            }
            assert_eq!(reader.doctype_comments().count(), 0);
            let mut taken = 0;
            while reader.next_event().await.unwrap().is_some() {
                taken += reader.take_comments().len();
            }
            taken += reader.take_comments().len();
            assert_eq!(taken, if kept { 2 } else { 0 });
            assert_eq!(reader.comments().count(), 2);
            assert_eq!(reader.doctype_comments().count(), 2);
            assert_eq!(reader.doctype_comments().first(), Some(at('§')));
            assert_eq!(reader.instructions().count(), 3);
            assert_eq!(reader.instructions().first(), Some(at('¶')));
        }
    }
}

#[tokio::test]
async fn comments_that_are_held_are_limited() {
    let open = "<Ontology xmlns='http://www.w3.org/2002/07/owl#'>";
    let document = format!("{open}{}", "<!--a-->".repeat(100_000));
    let mut reader = OwlXmlReader::new(document.as_bytes(), config()).with_comments(size(1000));
    reader.next_event().await.unwrap();
    assert!(matches!(
        reader.next_event().await,
        Err(Error::CommentLimit { limit: 1000 })
    ));
    let position = reader.error_position().unwrap().byte_offset();
    assert!(position < 1000);
    assert_eq!((position - open.len() as u64) % 8, 0);

    let axiom = "<!-- comment --><Declaration><Class IRI='urn:c'/></Declaration>";
    let document = format!("{open}{}</Ontology>", axiom.repeat(1000));
    let mut reader = OwlXmlReader::new(document.as_bytes(), config()).with_comments(size(200));
    let mut seen = 0;
    while reader.next_event().await.unwrap().is_some() {
        seen += reader.take_comments().len();
    }
    assert_eq!(seen, 1000);
}
