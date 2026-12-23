//! Recognising an XML event that the buffered input holds completely.

use memchr::{memchr, memchr2, memchr3};

/// The bytes at the tokenizer's position, as far as they are buffered.
///
/// [`NextEvent::is_complete`] answers whether the tokenizer can read the
/// next event from these bytes alone. It recognises only the frequent forms
/// and answers `false` for everything else, so a `true` is always right and
/// a `false` merely sends the event down the path that awaits input.
pub(crate) struct NextEvent<'a>(&'a [u8]);

impl<'a> NextEvent<'a> {
    pub(crate) const fn new(buffered: &'a [u8]) -> Self {
        Self(buffered)
    }

    pub(crate) fn is_complete(&self) -> bool {
        match self.0 {
            // Comments, CDATA, DOCTYPE and processing instructions, and
            // references, take the general path.
            [] | [b'<', b'!' | b'?', ..] | [b'&', ..] => false,
            // The tokenizer gives quotes the same meaning in end tags,
            // where they are always an error.
            [b'<', rest @ ..] => Self::closes_tag(rest),
            // Text ends before the next markup or reference.
            text => memchr2(b'<', b'&', text).is_some(),
        }
    }

    /// Whether `tag`, the bytes after `<`, holds a `>` outside quoted
    /// attribute values, which ends the tag.
    fn closes_tag(mut tag: &[u8]) -> bool {
        while let Some(at) = memchr3(b'>', b'"', b'\'', tag) {
            let quote = tag[at];
            if quote == b'>' {
                return true;
            }
            let Some(close) = memchr(quote, &tag[at + 1..]) else {
                return false;
            };
            tag = &tag[at + 1 + close + 1..];
            // Usually the last value ends the tag.
            if matches!(tag, [b'>', ..] | [b'/', b'>', ..]) {
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::NextEvent;

    fn complete(bytes: &str) -> bool {
        NextEvent::new(bytes.as_bytes()).is_complete()
    }

    #[test]
    fn recognises_complete_tags_and_text() {
        assert!(complete("<Class IRI=\"a\"/>"));
        assert!(complete("<Literal x='a>b'>text"));
        assert!(complete("</Class>"));
        assert!(complete("text<"));
        assert!(complete("text&amp;"));
    }

    #[test]
    fn defers_incomplete_or_uncommon_events() {
        assert!(!complete(""));
        assert!(!complete("<Class IRI=\"a>"));
        assert!(!complete("<Class IRI='a'"));
        assert!(!complete("</Class"));
        assert!(!complete("</Class'>"));
        assert!(!complete("text"));
        assert!(!complete("&amp;"));
        assert!(!complete("<!-- c -->"));
        assert!(!complete("<?pi?>"));
    }
}
