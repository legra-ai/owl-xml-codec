//! The text one axiom may hold, and the text a whole document may expand to.

use crate::Error;

/// Counts the bytes of the IRIs, literals, language tags and anonymous
/// individuals the reader makes from a document.
///
/// Such text can be far longer than the markup that asks for it: a name of
/// a few bytes stands for its whole namespace or base, and a reference for
/// the whole replacement text of its entity.
pub(crate) struct TextBudget {
    /// The bytes made for the current axiom.
    axiom: usize,
    axiom_limit: usize,
    /// The bytes made for the axioms before it.
    document: u64,
    /// The bytes of the document read so far.
    read: u64,
}

impl TextBudget {
    /// A document may expand to this many times the input read so far.
    const EXPANSION_FACTOR: u64 = 256;
    /// Less expansion than this is never refused.
    const FREE_EXPANSION: u64 = 16 * 1024 * 1024;

    pub(crate) const fn new(axiom_limit: usize) -> Self {
        Self {
            axiom: 0,
            axiom_limit,
            document: 0,
            read: 0,
        }
    }

    /// Record that the document was read up to `bytes`.
    pub(crate) const fn read_to(&mut self, bytes: u64) {
        self.read = bytes;
    }

    /// Start counting for another direct member of the ontology, unless
    /// those before it expand to too much.
    pub(crate) const fn begin_axiom(&mut self) -> Result<(), Error> {
        self.document = self.document.saturating_add(self.axiom as u64);
        self.axiom = 0;
        if self.document > Self::FREE_EXPANSION {
            let limit = self.read.saturating_mul(Self::EXPANSION_FACTOR);
            if self.document > limit {
                return Err(Error::ExpansionLimit {
                    limit: if limit > Self::FREE_EXPANSION {
                        limit
                    } else {
                        Self::FREE_EXPANSION
                    },
                });
            }
        }
        Ok(())
    }

    /// Count `bytes` that are kept for the current axiom.
    pub(crate) const fn charge(&mut self, bytes: usize) -> Result<(), Error> {
        self.axiom = self.axiom.saturating_add(bytes);
        if self.axiom > self.axiom_limit {
            return Err(Error::AxiomTextLimit {
                limit: self.axiom_limit,
            });
        }
        Ok(())
    }
}
