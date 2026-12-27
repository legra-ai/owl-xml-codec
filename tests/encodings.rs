//! Documents in encodings other than UTF-8.

mod common;

use common::encodings::{Form, Outcome, config, document, limited, read};
use common::pieces::Pieces;
use encoding_rs::Encoding;
use owl_xml_codec::{EncodingError, Error, MemoryBudget, OwlXmlReader};

fn table(name: &str) -> Form {
    Form::Table(Encoding::for_label(name.as_bytes()).unwrap())
}

/// The document gives the events and comments of the same one in UTF-8, each
/// at the place of the same characters, however it arrives and whatever the
/// budget.
async fn same_as_utf8(form: Form, mark: &[u8], name: &str, word: &str) {
    let utf8 = document("UTF-8", word);
    let expected = read(utf8.as_bytes(), usize::MAX, config()).await;
    assert!(expected.result.is_ok(), "{:?}", expected.result);
    assert_eq!((expected.events.len(), expected.comments.len()), (6, 3));
    let bytes = [mark, &form.encode(&document(name, word))].concat();
    let place = |at: u64| {
        let rest = &utf8[usize::try_from(at).unwrap()..];
        (bytes.len() - form.encode(rest).len()) as u64
    };
    for budget in [512, 4096] {
        for piece in [1, 3, 1000, usize::MAX] {
            let config = config()
                .with_memory_budget(MemoryBudget::new(budget))
                .unwrap();
            let seen = read(&bytes, piece, config).await;
            let context = format!("{name}, budget {budget}, pieces of {piece}");
            assert!(seen.result.is_ok(), "{context}: {:?}", seen.result);
            assert_eq!(seen.events, expected.events, "{context}");
            assert_eq!(seen.comments.len(), 3, "{context}");
            for ((text, at), (expected, utf8_at)) in seen.comments.iter().zip(&expected.comments) {
                assert_eq!(text, expected, "{context}");
                assert_eq!(at.byte_offset(), place(utf8_at.byte_offset()), "{context}");
                assert_eq!(at.line(), utf8_at.line(), "{context}");
            }
            for (at, utf8_at) in seen.positions.iter().zip(&expected.positions) {
                assert_eq!(at.byte_offset(), place(utf8_at.byte_offset()), "{context}");
                assert_eq!(at.line(), utf8_at.line(), "{context}");
            }
            let (at, utf8_at) = (seen.instruction.unwrap(), expected.instruction.unwrap());
            assert_eq!(at.byte_offset(), place(utf8_at.byte_offset()), "{context}");
            let (at, utf8_at) = (seen.doctype_comment, expected.doctype_comment);
            let (at, utf8_at) = (at.unwrap(), utf8_at.unwrap());
            assert_eq!(at.byte_offset(), place(utf8_at.byte_offset()), "{context}");
            assert_eq!(at.line(), utf8_at.line(), "{context}");
        }
    }
}

#[tokio::test]
async fn single_byte_encodings() {
    same_as_utf8(Form::Utf8, b"", "US-ASCII", "word").await;
    same_as_utf8(Form::Utf8, b"\xEF\xBB\xBF", "UTF-8", "wórd").await;
    same_as_utf8(Form::Latin1, b"", "ISO-8859-1", "Größe").await;
    for (name, word) in [
        ("windows-1252", "Œuvre"),
        ("ISO-8859-5", "слово"),
        ("ISO-8859-9", "ığüşöç"),
    ] {
        same_as_utf8(table(name), b"", name, word).await;
    }
}

#[tokio::test]
async fn multi_byte_encodings() {
    for (name, word) in [
        ("GB18030", "中𠀀字"),
        ("Big5", "中文字"),
        ("Shift_JIS", "日本語カナ"),
        ("EUC-KR", "한국어"),
    ] {
        same_as_utf8(table(name), b"", name, word).await;
    }
    let word = "aé中𠀀b";
    same_as_utf8(Form::Utf16Be, b"\xFE\xFF", "UTF-16", word).await;
    same_as_utf8(Form::Utf16Le, b"\xFF\xFE", "utf-16", word).await;
    same_as_utf8(Form::Utf16Le, b"", "UTF-16LE", word).await;
}

/// RFC 7303, section 3: a byte order mark, then the caller's encoding, then
/// the XML declaration.
#[tokio::test]
async fn the_encoding_of_the_caller() {
    let text = document("ISO-8859-1", "слово");
    let utf8 = document("UTF-8", "слово");
    let expected = read(utf8.as_bytes(), usize::MAX, config()).await;
    for (given, mark, form) in [
        ("utf-8", &b""[..], Form::Utf8),
        ("koi8-r", b"", table("koi8-r")),
        ("utf-16", b"", Form::Utf16Be),
        ("koi8-r", b"\xEF\xBB\xBF", Form::Utf8),
        ("utf-8", b"\xFF\xFE", Form::Utf16Le),
    ] {
        let bytes = [mark, &form.encode(&text)].concat();
        for piece in [1, usize::MAX] {
            let config = config().with_encoding(given.parse().unwrap());
            let seen = read(&bytes, piece, config).await;
            assert!(seen.result.is_ok(), "{given}, {form:?}: {:?}", seen.result);
            assert_eq!(seen.events, expected.events);
        }
    }
}

#[tokio::test]
async fn wrong_bytes_are_reported_where_they_are() {
    for (form, name, wrong) in [
        (Form::Utf8, "US-ASCII", &b"\xE9 "[..]),
        (Form::Utf8, "UTF-8", b"\xC3<"),
        (Form::Utf8, "UTF-8", b"\xE4\xB8"),
        (Form::Utf8, "UTF-8", b"\xED\xA0\x80-->"),
        (table("Shift_JIS"), "Shift_JIS", b"\x82<"),
        (Form::Utf16Le, "UTF-16LE", b"\x00\xD8<\0"),
        (Form::Utf16Le, "UTF-16LE", b"<"),
    ] {
        for (before, text) in [("", "<Import>"), ("<Import>", "urn:a\n b"), ("", "<!--\n")] {
            let head = format!(
                "<?xml version='1.0' encoding='{name}'?>\n\
                 <Ontology xmlns='http://www.w3.org/2002/07/owl#'>{before}"
            );
            let mut bytes = form.encode(&format!("{head}{text}"));
            let offset = bytes.len() as u64;
            bytes.extend(wrong);
            for piece in [1, 2, usize::MAX] {
                let seen = read(&bytes, piece, config()).await;
                let Err(Error::Encoding(error)) = seen.result else {
                    panic!("{name}, {text:?}: {:?}", seen.result)
                };
                let expected = EncodingError::Malformed {
                    encoding: name.parse().unwrap(),
                    byte_offset: offset,
                    line: (2 + text.matches('\n').count() as u64).try_into().unwrap(),
                };
                assert_eq!(error, expected);
                // The reader itself names the start of the XML event.
                let at = if text == "<Import>" { text.len() } else { 0 };
                let event = form.encode(&format!("{head}{}", &text[..at])).len();
                assert_eq!(seen.failed_at.unwrap().byte_offset(), event as u64);
            }
        }
    }
}

/// A source that fails within a character says nothing about the document.
#[tokio::test]
async fn a_source_that_fails_is_no_wrong_encoding() {
    let head = "<Ontology xmlns='http://www.w3.org/2002/07/owl#'><Import>";
    let bytes = [head.as_bytes(), b"\xE4\xB8"].concat();
    for piece in [1, usize::MAX] {
        let mut reader = OwlXmlReader::new(Pieces::new(&bytes, piece).failing(), config());
        assert!(matches!(reader.next_event().await, Ok(Some(_))));
        let result = reader.next_event().await;
        assert!(matches!(result, Err(Error::Io(_))), "{result:?}");
        assert_eq!(reader.error_position(), None);
    }
}

#[tokio::test]
async fn names_that_cannot_be_right_are_refused() {
    let refused = |bytes: Vec<u8>| async move {
        let [one, all] = [
            read(&bytes, 1, config()).await,
            read(&bytes, usize::MAX, config()).await,
        ];
        assert_eq!(format!("{one:?}"), format!("{all:?}"));
        assert!(all.failed_at.unwrap().byte_offset() == 0);
        all.result.unwrap_err()
    };
    let error = refused(document("x-unknown", "e").into()).await;
    let name = "x-unknown".into();
    let expected = EncodingError::Unsupported { name };
    assert!(matches!(error, Error::Encoding(error) if error == expected));
    for bytes in [
        document("UTF-16", "e").into_bytes(),
        [&b"\xEF\xBB\xBF"[..], document("latin1", "e").as_bytes()].concat(),
        Form::Utf16Le.encode(&document("UTF-8", "e")),
    ] {
        let error = refused(bytes).await;
        assert!(
            matches!(error, Error::Encoding(EncodingError::Contradiction { .. })),
            "{error:?}"
        );
    }
    let error = refused(Form::Utf16Be.encode("<Ontology/>")).await;
    assert!(matches!(
        error,
        Error::Encoding(EncodingError::NoByteOrderMark)
    ));
}

/// The document limit counts the bytes of the source, also where a character
/// is cut or the length of one is only assumed.
#[tokio::test]
async fn the_document_limit_counts_the_source() {
    // The euro sign is one byte in GBK, and counts as two in places.
    for (form, name, word) in [
        (Form::Latin1, "ISO-8859-1", "é"),
        (Form::Utf16Le, "UTF-16LE", "é"),
        (table("GB18030"), "GB18030", "中𠀀"),
        (Form::Utf8, "windows-1252", "e"),
    ] {
        let bytes = form.encode(&document(name, word));
        for piece in [1, usize::MAX] {
            let fits = read(&bytes, piece, limited(bytes.len())).await;
            assert!(fits.result.is_ok(), "{name}: {:?}", fits.result);
            for less in [1, 2, 3, 40] {
                let limit = bytes.len() - less;
                let Outcome { result, .. } = read(&bytes, piece, limited(limit)).await;
                assert!(
                    matches!(result, Err(Error::InputLimit { limit: seen }) if seen == limit),
                    "{name}, {less}: {result:?}"
                );
            }
        }
    }
    let mut bytes = document("GBK", "e")
        .replace("eeeeee", "@@@@@@")
        .into_bytes();
    for byte in &mut bytes {
        if *byte == b'@' {
            *byte = 0x80;
        }
    }
    let fits = read(&bytes, usize::MAX, limited(bytes.len())).await;
    assert!(fits.result.is_ok(), "{:?}", fits.result);
}

/// The limit of an event counts UTF-8, whatever the source.
#[tokio::test]
async fn the_event_limit_counts_the_decoded_text() {
    let nonzero = |value: usize| value.try_into().unwrap();
    // 900 characters after a CDATA section.
    let bytes = Form::Latin1.encode(&document("ISO-8859-1", "é"));
    for (limit, fits) in [(2000, true), (1799, false)] {
        for piece in [1, usize::MAX] {
            let config = config().with_state_limits(nonzero(limit), nonzero(64));
            let result = read(&bytes, piece, config).await.result;
            assert_eq!(result.is_ok(), fits, "{result:?}");
            assert!(fits || matches!(result, Err(Error::EventLimit { .. })));
        }
    }
}
