//! Comments that are written come back with the same text and place.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use owl_xml_codec::{
    Comment, CommentPlace, Config, DocumentPosition, EventComments, EventNumber, OntologyEvent,
    OwlXmlReader, OwlXmlWriter, WriteError, WriteLimits,
};

/// A document read with its comments.
struct Document {
    events: Vec<OntologyEvent>,
    comments: Vec<(CommentPlace, Comment)>,
}

fn comment(text: &str, is_detached: bool) -> Comment {
    Comment::new(text.to_owned(), DocumentPosition::START, is_detached)
}

/// The number of the event that a comment goes with, and whether it is
/// beside it. A comment within an event is written above it.
const fn owner(place: CommentPlace) -> Option<(u64, bool)> {
    match place {
        CommentPlace::Above(event) | CommentPlace::Within(event) => Some((event.get(), false)),
        CommentPlace::Beside(event) => Some((event.get(), true)),
        CommentPlace::Start | CommentPlace::End => None,
    }
}

impl Document {
    /// The comments of one place.
    fn at(&self, is_there: impl Fn(CommentPlace) -> bool) -> Vec<Comment> {
        let there = self.comments.iter().filter(|(place, _)| is_there(*place));
        there.map(|(_, comment)| comment.clone()).collect()
    }

    /// The places and texts as they are after writing.
    fn written(&self) -> Vec<(CommentPlace, String)> {
        let comments = self.comments.iter();
        comments
            .map(|(place, comment)| {
                let place = match *place {
                    CommentPlace::Within(event) => CommentPlace::Above(event),
                    place => place,
                };
                (place, comment.text().to_owned())
            })
            .collect()
    }

    /// The same events, each with two comments above and one beside it, and
    /// two at the start and at the end.
    fn with_comments_everywhere(mut self) -> Self {
        self.comments = vec![
            (CommentPlace::Start, comment(" start", true)),
            (CommentPlace::Start, comment("", false)),
        ];
        for (index, _) in self.events.iter().enumerate() {
            let event = EventNumber::new(index as u64);
            let named = |what: &str| format!(" {what} {index}");
            // Below an empty line, a comment before the first event would be
            // above it, and not at the start.
            let above = [
                comment(&named("above"), index > 0),
                comment(&named("also above"), false),
            ];
            let beside = comment(&named("beside"), index % 3 == 0);
            self.comments
                .extend(above.map(|it| (CommentPlace::Above(event), it)));
            self.comments.push((CommentPlace::Beside(event), beside));
        }
        self
    }
}

impl Document {
    async fn read(text: &str) -> Self {
        let base = Iri::parse_owned("urn:base".to_owned()).unwrap();
        let config = Config::new(base, size(1 << 20));
        let mut reader = OwlXmlReader::new(text.as_bytes(), config).with_comments(size(1 << 20));
        let (mut events, mut comments) = (Vec::new(), Vec::new());
        while let Some(event) = reader.next_event().await.unwrap() {
            events.push(event);
            comments.extend(reader.take_comments());
        }
        comments.extend(reader.take_comments());
        Self { events, comments }
    }

    async fn write(&self) -> String {
        let mut writer = writer(1 << 16);
        let start = self.at(|place| place == CommentPlace::Start);
        writer.write_comments(&start).await.unwrap();
        for (index, event) in self.events.iter().enumerate() {
            let of = |beside| self.at(|place| owner(place) == Some((index as u64, beside)));
            let comments = EventComments {
                above: &of(false),
                beside: &of(true),
            };
            writer.write_commented(event, comments).await.unwrap();
        }
        // No event has this number: they are above the end tag.
        let last = EventNumber::new(self.events.len() as u64);
        let last = self.at(|place| place == CommentPlace::Above(last));
        writer.write_comments(&last).await.unwrap();
        writer.finish().await.unwrap();
        let end = self.at(|place| place == CommentPlace::End);
        writer.write_comments(&end).await.unwrap();
        String::from_utf8(writer.into_inner()).unwrap()
    }

    /// Write and read this document, and expect the same.
    async fn check(self) -> String {
        let text = self.write().await;
        let again = Self::read(&text).await;
        assert_eq!(again.events, self.events, "{text}");
        assert_eq!(again.written(), self.written(), "{text}");
        assert_eq!(again.write().await, text);
        text
    }
}

fn size(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}

fn writer(event_bytes: usize) -> OwlXmlWriter<Vec<u8>> {
    let limits = WriteLimits {
        event_bytes: size(event_bytes),
        prefixes: 8,
    };
    OwlXmlWriter::new(Vec::new(), limits)
}

const DOCUMENT: &str = r#"<?xml version="1.0"?>
<!-- for all -->

<!-- above the
     header -->
<Ontology xmlns="http://www.w3.org/2002/07/owl#" ontologyIRI="urn:o"> <!-- beside the header -->
    <!-- a prefix -->
    <Prefix name="" IRI="urn:n#"/>
    <Import>urn:i</Import> <!-- one --> <!--two-->
    <Annotation>
        <!-- within -->
        <AnnotationProperty IRI="urn:a"/>
        <Literal>x</Literal>
    </Annotation>
    <!-- classes
           with a deeper line
         and one less deep -->

    <!-- really
         the class -->
    <Declaration><Class abbreviatedIRI=":A"/></Declaration> <!-- new
         over two lines -->
    <SubClassOf> <!-- also within -->
        <Class abbreviatedIRI=":A"/>
        <Class abbreviatedIRI=":B"/> <!-- and this -->
    </SubClassOf>
    <!-- last -->
</Ontology> <!-- after -->
<!---->
<!-- the end -->
"#;

#[tokio::test]
async fn a_document_keeps_its_comments() {
    let document = Document::read(DOCUMENT).await;
    assert_eq!(document.comments.len(), 16);
    document.check().await;

    let xmlns = r#"xmlns="http://www.w3.org/2002/07/owl#""#;
    for text in [
        format!("<Ontology {xmlns}/>"),
        format!("<!--a--><Ontology {xmlns}/><!--b-->"),
        format!("<!--a-->\n\n<!--b-->\n<Ontology {xmlns}><!--c-->\n<!--d--></Ontology>"),
        format!("<Ontology {xmlns}><!-->--><!--- a--><!--&amp;<b>]]>--></Ontology>"),
    ] {
        Document::read(&text).await.check().await;
    }
}

#[tokio::test]
async fn every_event_can_have_comments() {
    let mut document = Document::read(DOCUMENT).await.with_comments_everywhere();
    let last = CommentPlace::Above(EventNumber::new(document.events.len() as u64));
    document.comments.push((last, comment("last", false)));
    document
        .comments
        .push((CommentPlace::End, comment("end", false)));
    document.check().await;
}

#[tokio::test]
async fn the_layout_is_known() {
    let document = Document::read(r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"/>"#).await;
    let mut writer = writer(128);
    writer.write_comments(&[]).await.unwrap();
    writer.write_comments(&[comment("s", false)]).await.unwrap();
    let above = [comment("a\r\nb", true), comment("c", false)];
    let beside = [comment("d", false), comment("e\nf", false)];
    let comments = EventComments {
        above: &above,
        beside: &beside,
    };
    writer
        .write_commented(&document.events[0], comments)
        .await
        .unwrap();
    writer.finish().await.unwrap();
    writer.write_comments(&[comment("g", false)]).await.unwrap();
    let text = String::from_utf8(writer.into_inner()).unwrap();
    assert_eq!(
        text,
        "<!--s-->\n\n<!--a\nb-->\n\n<!--c-->\n\
         <Ontology xmlns=\"http://www.w3.org/2002/07/owl#\"> <!--d--> <!--e\nf-->\n\
         </Ontology>\n<!--g-->\n"
    );
}

#[tokio::test]
async fn a_comment_that_xml_does_not_allow_is_refused_with_its_event() {
    let document = Document::read(r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"/>"#).await;
    let header = &document.events[0];
    let mut writer = writer(128);
    let position = DocumentPosition::START.after(b"a\nb\n");
    for text in ["-----", "a -- b", "a-", "\u{1}", "\u{ffff}"] {
        let refused = [
            comment("fine", false),
            Comment::new(text.to_owned(), position, false),
        ];
        let above = EventComments {
            above: &refused,
            beside: &[],
        };
        let beside = EventComments {
            above: &[],
            beside: &refused,
        };
        for comments in [above, beside] {
            let error = writer.write_commented(header, comments).await.unwrap_err();
            assert!(
                matches!(error, WriteError::Comment { position: at, .. } if at == position),
                "{error}"
            );
            assert!(error.to_string().contains("line 3 "), "{error}");
        }
        let error = writer.write_comments(&refused).await.unwrap_err();
        assert!(matches!(error, WriteError::Comment { .. }));
    }
    let long = [comment(&"a".repeat(128), false)];
    let error = writer.write_comments(&long).await.unwrap_err();
    assert!(matches!(error, WriteError::EventLimit { limit: 128 }));

    // Nothing was written, and the writer goes on.
    writer.write_event(header).await.unwrap();
    writer.finish().await.unwrap();
    let text = String::from_utf8(writer.into_inner()).unwrap();
    assert!(text.starts_with("<Ontology") && !text.contains("<!--"));
}

#[tokio::test]
async fn an_empty_line_is_written_once() {
    let document = Document::read(r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><Declaration><Class IRI="urn:A"/></Declaration></Ontology>"#).await;
    let mut writer = writer(1 << 10);
    // The document starts here.
    writer.write_empty_line().await.unwrap();
    writer.write_comments(&[comment("a", false)]).await.unwrap();
    writer.write_empty_line().await.unwrap();
    let detached = [comment("b", true)];
    for event in &document.events {
        let comments = EventComments {
            above: &[],
            beside: &detached[..usize::from(matches!(event, OntologyEvent::Ontology(_)))],
        };
        writer.write_commented(event, comments).await.unwrap();
        writer.write_empty_line().await.unwrap();
        writer.write_empty_line().await.unwrap();
    }
    writer.finish().await.unwrap();
    writer.write_empty_line().await.unwrap();
    writer.write_comments(&detached).await.unwrap();
    writer.write_empty_line().await.unwrap();
    let text = String::from_utf8(writer.into_inner()).unwrap();
    assert_eq!(
        text,
        r#"<!--a-->

<Ontology xmlns="http://www.w3.org/2002/07/owl#"> <!--b-->

<Declaration><Class IRI="urn:A"/></Declaration>

</Ontology>

<!--b-->

"#
    );
    let again = Document::read(&text).await;
    assert_eq!(again.events, document.events);
}
