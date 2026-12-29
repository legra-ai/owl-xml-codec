//! [`Excerpt`]: a piece of the document, for an error, and [`Shortened`]: a
//! long IRI in a message.

use std::fmt;

/// Text of the document that an error shows. A document can have a very long
/// one, so at most [`Self::MAX_BYTES`] of it are kept.
///
/// It is displayed in quotation marks. Characters that nobody sees are codes,
/// such as `<U+200B>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Excerpt {
    // bounded: by `MAX_BYTES`.
    text: Box<str>,
    is_cut_before: bool,
    is_cut_after: bool,
}

impl Excerpt {
    /// The longest text that is kept whole.
    pub const MAX_BYTES: usize = 120;

    /// The start of `text`.
    pub(crate) fn new(text: &str) -> Self {
        Self::around(text, 0)
    }

    /// The part of `text` around the byte `at`, if it is too long.
    pub(crate) fn around(text: &str, at: usize) -> Self {
        let first = if text.len() <= Self::MAX_BYTES {
            0
        } else {
            text.floor_char_boundary(at.saturating_sub(Self::MAX_BYTES / 2))
        };
        let rest = &text[first..];
        let kept = &rest[..rest.floor_char_boundary(Self::MAX_BYTES)];
        Self {
            text: kept.into(),
            is_cut_before: first > 0,
            is_cut_after: kept.len() < rest.len(),
        }
    }

    /// The text, or the part of it that was kept.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// The text without quotation marks, for a message that has it between
    /// other characters.
    pub(crate) const fn unquoted(&self) -> Unquoted<'_> {
        Unquoted(self)
    }

    /// Whether the document has a longer text.
    #[must_use]
    pub const fn is_cut(&self) -> bool {
        self.is_cut_before || self.is_cut_after
    }
}

impl fmt::Display for Excerpt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "\"{}\"", self.unquoted())
    }
}

/// Displays an [`Excerpt`] without quotation marks.
pub(crate) struct Unquoted<'a>(&'a Excerpt);

impl fmt::Display for Unquoted<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_cut_before {
            f.write_str("…")?;
        }
        for character in self.0.text.chars() {
            Visible(character).fmt(f)?;
        }
        if self.0.is_cut_after {
            f.write_str("…")?;
        }
        Ok(())
    }
}

/// Displays an IRI, or the start and the end of a long one, with `…` between
/// them. For an error that keeps the whole IRI.
pub(crate) struct Shortened<'a>(pub(crate) &'a str);

impl Shortened<'_> {
    /// The characters that a message has of the start of a long IRI.
    const HEAD: usize = 100;
    /// The characters that a message has of its end.
    const TAIL: usize = 60;
}

impl fmt::Display for Shortened<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut write = |text: &str| text.chars().try_for_each(|c| Visible(c).fmt(f));
        let at = |place: Option<(usize, char)>| place.map_or(0, |(at, _)| at);
        // Looks at no more characters than it writes.
        if self.0.char_indices().nth(Self::HEAD + Self::TAIL).is_none() {
            return write(self.0);
        }
        write(&self.0[..at(self.0.char_indices().nth(Self::HEAD))])?;
        write("…")?;
        write(&self.0[at(self.0.char_indices().nth_back(Self::TAIL - 1))..])
    }
}

/// Displays a character, or its code if nobody would see it.
pub(crate) struct Visible(pub(crate) char);

impl Visible {
    /// Control characters, white space other than a plain space, what Unicode
    /// lets a program leave out when it shows a text
    /// (`Default_Ignorable_Code_Point`), and U+FFF9 to U+FFFB.
    fn is_invisible(&self) -> bool {
        self.0.is_control()
            || (self.0.is_whitespace() && self.0 != ' ')
            || matches!(
                self.0,
                '\u{AD}' | '\u{34F}' | '\u{61C}' | '\u{115F}' | '\u{1160}' | '\u{17B4}'
                | '\u{17B5}' | '\u{180B}'..='\u{180F}' | '\u{200B}'..='\u{200F}'
                | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{3164}'
                | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}' | '\u{FFA0}' | '\u{FFF0}'..='\u{FFFB}'
                | '\u{FFFE}' | '\u{FFFF}' | '\u{1BCA0}'..='\u{1BCA3}'
                | '\u{1D173}'..='\u{1D17A}' | '\u{E0000}'..='\u{E0FFF}'
            )
    }
}

impl fmt::Display for Visible {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_invisible() {
            write!(f, "<U+{:04X}>", u32::from(self.0))
        } else {
            write!(f, "{}", self.0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Excerpt, Shortened, Visible};

    #[test]
    fn a_long_iri_has_its_start_and_its_end() {
        let whole = format!("{}{}", "é".repeat(100), "z".repeat(60));
        assert_eq!(Shortened(&whole).to_string(), whole);
        let long = format!("{}-{}", "é".repeat(100), "z".repeat(60));
        let expected = format!("{}…{}", "é".repeat(100), "z".repeat(60));
        assert_eq!(Shortened(&long).to_string(), expected);
        assert_eq!(Shortened("a\u{200B}b").to_string(), "a<U+200B>b");
    }

    #[test]
    fn what_nobody_sees_is_a_code() {
        let text = "a b\u{200B}c\u{A0}d\ne\u{202E}\u{1}é";
        assert_eq!(
            Excerpt::new(text).to_string(),
            "\"a b<U+200B>c<U+00A0>d<U+000A>e<U+202E><U+0001>é\""
        );
        for (character, code) in [
            ('\u{1BCA0}', "<U+1BCA0>"),
            ('\u{1BCA3}', "<U+1BCA3>"),
            ('\u{1D173}', "<U+1D173>"),
            ('\u{1D17A}', "<U+1D17A>"),
            ('\u{E0001}', "<U+E0001>"),
        ] {
            assert_eq!(Visible(character).to_string(), code);
        }
        // A note, next to the format characters of music.
        assert_eq!(Visible('\u{1D15F}').to_string(), "\u{1D15F}");
    }

    #[test]
    fn a_long_text_is_cut_around_the_place_that_counts() {
        let whole = "é".repeat(Excerpt::MAX_BYTES / 2);
        assert!(!Excerpt::new(&whole).is_cut());
        assert_eq!(Excerpt::new(&whole).as_str(), whole);

        let long = format!("a{whole}[{whole}");
        let start = Excerpt::new(&long);
        assert!(start.as_str().starts_with("aé") && start.is_cut());
        assert!(start.to_string().ends_with("é…\""), "{start}");

        let around = Excerpt::around(&long, whole.len() + 1);
        assert!(around.as_str().contains('['), "{around}");
        assert!(around.as_str().len() <= Excerpt::MAX_BYTES);
        let text = around.to_string();
        assert!(text.starts_with("\"…é") && text.ends_with("é…\""));
    }
}
