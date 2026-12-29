//! [`ElementName`]: the name of an element, for an error.

use std::fmt;

/// The local name of an element in the namespace of OWL, such as `DLSafeRule`.
/// A document chooses it, so it is cut after [`Self::MAX_BYTES`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ElementName {
    // bounded: by `MAX_BYTES`.
    text: Box<str>,
    is_cut: bool,
}

impl ElementName {
    /// The longest name that is kept whole. Those of OWL 2 and of its
    /// extensions for rules are all shorter.
    pub const MAX_BYTES: usize = 64;

    pub(crate) fn new(name: &str) -> Self {
        let text = &name[..name.floor_char_boundary(Self::MAX_BYTES)];
        Self {
            text: text.into(),
            is_cut: text.len() < name.len(),
        }
    }

    /// The name, or its start if it is too long.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// Whether the document has a longer name.
    #[must_use]
    pub const fn is_cut(&self) -> bool {
        self.is_cut
    }
}

impl fmt::Display for ElementName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)?;
        if self.is_cut {
            f.write_str("...")?;
        }
        Ok(())
    }
}
