//! Text that was decoded before the reader gets it, so that its XML
//! declaration names an encoding it is no longer in.

mod common;

use common::encodings::{config, document, read};
use owl_xml_codec::{CharacterEncoding, Config, OntologyEvent, OwlXmlReader};

async fn from_text(text: &str, config: Config) -> Vec<OntologyEvent> {
    let mut reader = OwlXmlReader::from_text(text, config);
    let mut events = Vec::new();
    while let Some(event) = reader.next_event().await.unwrap() {
        events.push(event);
    }
    events
}

#[tokio::test]
async fn the_declaration_does_not_count_for_decoded_text() {
    let word = "é中𠀀";
    let expected = from_text(&document("UTF-8", word), config()).await;
    assert_eq!(expected.len(), 6);
    assert!(format!("{expected:?}").contains(word));
    for name in [
        "ISO-8859-1",
        "windows-1252",
        "Shift_JIS",
        "UTF-16",
        "UTF-16LE",
        "US-ASCII",
        "x-unknown",
    ] {
        let given = config().with_encoding("koi8-r".parse().unwrap());
        for mark in ["", "\u{FEFF}"] {
            let text = format!("{mark}{}", document(name, word));
            for config in [config(), given.clone()] {
                assert_eq!(from_text(&text, config).await, expected, "{name}, {mark:?}");
            }
            // The same as a stream.
            for piece in [1, usize::MAX] {
                let config = config().with_encoding(CharacterEncoding::UTF_8);
                let outcome = read(text.as_bytes(), piece, config).await;
                outcome.result.unwrap();
                assert_eq!(outcome.events, expected, "{name}, {mark:?}, {piece}");
            }
        }
    }
}
