//! The `xml:base` scopes of the open elements.

use iri_rfc3987::Iri;

/// The document base and the `xml:base` overrides of open elements.
///
/// Most elements inherit their base, so only an element that declares
/// `xml:base` stores one; nothing is copied per element.
pub(super) struct Bases {
    document: Iri<String>,
    // bounded: at most one entry per open element, capped by the nesting
    // depth limit; each entry records the depth of the element declaring it.
    overrides: Vec<(usize, Iri<String>)>,
}

impl Bases {
    pub(super) fn new(document: Iri<String>) -> Self {
        Self {
            document,
            overrides: Vec::new(),
        }
    }

    /// The base in effect for the innermost open element.
    pub(super) fn current(&self) -> &Iri<String> {
        self.overrides
            .last()
            .map_or(&self.document, |(_, base)| base)
    }

    /// Record the `xml:base` of the element opened at `depth`.
    pub(super) fn enter(&mut self, depth: usize, base: Iri<String>) {
        self.overrides.push((depth, base));
    }

    /// Forget the `xml:base` of the element at `depth`, once it is closed.
    pub(super) fn leave(&mut self, depth: usize) {
        if self.overrides.last().is_some_and(|(at, _)| *at == depth) {
            self.overrides.pop();
        }
    }
}
