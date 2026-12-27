//! What the reader tells about the encoding of a document.

mod common;

use common::encodings::{Form, config, limited};
use common::pieces::Pieces;
use owl_xml_codec::{CharacterEncoding, Config, EncodingError, Error, OwlXmlReader};
use tokio::io::AsyncRead;

const PIECES: [usize; 4] = [1, 3, 50, usize::MAX];

/// What the reader tells after a document.
#[derive(Debug, Eq, PartialEq)]
struct Told {
    encoding: Option<&'static str>,
    declared: Option<String>,
}

impl Told {
    fn new(encoding: Option<&'static str>, declared: Option<&str>) -> Self {
        Self {
            encoding,
            declared: declared.map(Into::into),
        }
    }

    fn by<R: AsyncRead + Unpin>(reader: &OwlXmlReader<R>) -> Self {
        Self::new(
            reader.encoding().map(CharacterEncoding::name),
            reader.declared_encoding(),
        )
    }
}

/// Reads to the end or an error, and asks at every event and then.
async fn told<R: AsyncRead + Unpin>(mut reader: OwlXmlReader<R>) -> (Told, Result<(), Error>) {
    assert_eq!(Told::by(&reader), Told::new(None, None), "nothing is read");
    let mut before = None;
    let result = loop {
        match reader.next_event().await {
            Ok(Some(_)) => {
                let now = Told::by(&reader);
                assert!(before.is_none_or(|before| before == now), "{now:?}");
                before = Some(now);
            }
            Ok(None) => break Ok(()),
            Err(error) => break Err(error),
        }
    };
    let told = Told::by(&reader);
    assert!(before.is_none_or(|before| before == told), "{told:?}");
    // It stays when the reader is asked again.
    assert_eq!(reader.next_event().await.is_err(), result.is_err());
    assert_eq!(Told::by(&reader), told);
    (told, result)
}

/// The document as bytes, in pieces of each size.
async fn told_of_bytes(bytes: &[u8], config: Config) -> (Told, Result<(), Error>) {
    let mut results = Vec::new();
    for piece in PIECES {
        let reader = OwlXmlReader::new(Pieces::new(bytes, piece), config.clone());
        results.push(told(reader).await);
    }
    assert!(
        results.iter().all(|(told, _)| *told == results[0].0),
        "{results:?}"
    );
    results.remove(0)
}

/// A document of several input buffers behind `start`.
fn document(start: &str) -> String {
    let axioms = "<Declaration><Class IRI='http://e.org/s'/></Declaration>\n".repeat(300);
    format!("{start}<Ontology xmlns='http://www.w3.org/2002/07/owl#'>{axioms}</Ontology>")
}

fn named(name: &str) -> String {
    document(&format!("<?xml version=\"1.0\" encoding=\"{name}\"?>\n"))
}

const UNNAMED: &str = "<?xml version='1.0' standalone='yes'?>";

#[tokio::test]
async fn what_tells_the_encoding() {
    let mark = |text: String| format!("\u{FEFF}{text}");
    for (form, text, given, encoding, declared) in [
        // None of them.
        (Form::Utf8, document(""), None, "UTF-8", None),
        (Form::Utf8, document(UNNAMED), None, "UTF-8", None),
        // The XML declaration.
        (Form::Utf8, named("utf8"), None, "UTF-8", Some("utf8")),
        (
            Form::Latin1,
            named("Latin1"),
            None,
            "ISO-8859-1",
            Some("Latin1"),
        ),
        (
            Form::Utf16Le,
            named("UTF-16"),
            None,
            "UTF-16LE",
            Some("UTF-16"),
        ),
        // The byte order mark.
        (Form::Utf8, mark(document("")), None, "UTF-8", None),
        (
            Form::Utf8,
            mark(named("utf-8")),
            Some("koi8-r"),
            "UTF-8",
            Some("utf-8"),
        ),
        (Form::Utf16Be, mark(document("")), None, "UTF-16BE", None),
        (
            Form::Utf16Be,
            mark(named("UTF-16")),
            None,
            "UTF-16BE",
            Some("UTF-16"),
        ),
        // The caller.
        (Form::Utf8, document(""), Some("koi8-r"), "KOI8-R", None),
        (
            Form::Utf8,
            named("ISO-8859-1"),
            Some("utf-8"),
            "UTF-8",
            Some("ISO-8859-1"),
        ),
        (
            Form::Latin1,
            named("x-unknown"),
            Some("cp1252"),
            "windows-1252",
            Some("x-unknown"),
        ),
        (
            Form::Utf16Be,
            named("utf-8"),
            Some("utf-16"),
            "UTF-16BE",
            Some("utf-8"),
        ),
    ] {
        let mut config = config();
        if let Some(given) = given {
            config = config.with_encoding(given.parse().unwrap());
        }
        let (told, result) = told_of_bytes(&form.encode(&text), config).await;
        result.unwrap();
        assert_eq!(told, Told::new(Some(encoding), declared), "{form:?}");
    }
}

#[tokio::test]
async fn decoded_text() {
    for (text, declared) in [
        (document(""), None),
        (document(UNNAMED), None),
        (document("<?xml-stylesheet encoding='koi8-r'?>"), None),
        (document("<!-- <?xml encoding='koi8-r'?> -->"), None),
        (named("UTF-8"), Some("UTF-8")),
        (named("ISO-8859-1"), Some("ISO-8859-1")),
        (named("UTF-16"), Some("UTF-16")),
        (named("x-unknown"), Some("x-unknown")),
    ] {
        for mark in ["", "\u{FEFF}"] {
            let text = format!("{mark}{text}");
            let (told, result) = told(OwlXmlReader::from_text(&text, config())).await;
            result.unwrap();
            assert_eq!(told, Told::new(Some("UTF-8"), declared));
        }
    }
}

/// A document that is refused for its encoding.
#[tokio::test]
async fn after_an_encoding_error() {
    let marked = |name| format!("\u{FEFF}{}", named(name));
    for (form, text, encoding, declared) in [
        (Form::Utf8, named("x-unknown"), None, "x-unknown"),
        (Form::Utf8, named("UTF-32"), None, "UTF-32"),
        (Form::Utf8, named("UTF-16"), None, "UTF-16"),
        (Form::Utf8, marked("Latin1"), Some("UTF-8"), "Latin1"),
        (Form::Utf16Le, marked("utf-8"), Some("UTF-16LE"), "utf-8"),
    ] {
        let (told, result) = told_of_bytes(&form.encode(&text), config()).await;
        assert!(matches!(result, Err(Error::Encoding(_))), "{result:?}");
        assert_eq!(told, Told::new(encoding, Some(declared)));
    }
    // The first bytes of UTF-32, and no declaration that could be read.
    let (told, result) = told_of_bytes(b"\0\0\0<\0\0\0?", config()).await;
    assert!(matches!(
        result,
        Err(Error::Encoding(EncodingError::Unsupported { .. }))
    ));
    assert_eq!(told, Told::new(None, None));
    // Wrong bytes, at once and behind several input buffers.
    for (name, encoding) in [("utf-8", "UTF-8"), ("ascii", "US-ASCII")] {
        let start = format!("<?xml version='1.0' encoding='{name}'?>");
        for text in [start, named(name)] {
            let bytes = [text.as_bytes(), b"\xFF<r/>"].concat();
            let (told, result) = told_of_bytes(&bytes, config()).await;
            assert!(matches!(result, Err(Error::Encoding(_))), "{result:?}");
            assert_eq!(told, Told::new(Some(encoding), Some(name)));
        }
    }
}

/// A document that is refused for something else, some of them before or at
/// the declaration itself.
#[tokio::test]
async fn after_another_error() {
    for start in [
        "<?xml version='1.1' encoding='latin1'?>",
        "<?xml version='1.0' encoding='latin1'?><r></s>",
        "<?xml version='1.0' encoding='latin1'?>\n<?xml version='1.0' encoding='koi8-r'?>",
    ] {
        let (told, result) = told_of_bytes(document(start).as_bytes(), config()).await;
        assert!(result.is_err());
        assert_eq!(told, Told::new(Some("ISO-8859-1"), Some("latin1")));
    }
    // One that does not start the document is not its declaration.
    let late = document("\n<?xml version='1.0' encoding='latin1'?>");
    let (told, result) = told_of_bytes(late.as_bytes(), config()).await;
    assert!(matches!(result, Err(Error::Syntax(_))), "{result:?}");
    assert_eq!(told, Told::new(Some("UTF-8"), None));
    // The first read has more than the whole document may have.
    let text = named("latin1");
    let (told, result) = told_of_bytes(text.as_bytes(), limited(100)).await;
    assert!(
        matches!(result, Err(Error::InputLimit { .. })),
        "{result:?}"
    );
    assert_eq!(told, Told::new(Some("ISO-8859-1"), Some("latin1")));
}
