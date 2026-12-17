//! The OWL/XML `nodeID` written for one anonymous individual.

use iri_rfc3987::Iri;
use owl_structural_model::BlankNodeId;

use crate::prefix_table::NcName;

/// How an anonymous individual's identity is spelled as an XML NCName.
///
/// The document's scope is the scope of its first anonymous individual.
/// A label of that scope that is an NCName and cannot be mistaken for an
/// encoding is written as is. Every other label of that scope is written as
/// `b` + hex(label), and a label of any other scope as `b` + hex(scope) +
/// `_` + hex(label), the scheme of the rdf-xml-codec writer. Encodings
/// consist of `b` followed only by lowercase hex digits and `_`; a plain
/// label of that shape is encoded too, so plain and encoded IDs never meet,
/// and hex digits never include `_`, so the two encodings never meet.
pub(super) enum NodeId<'a> {
    Plain(&'a str),
    Label(&'a str),
    Scoped { scope: &'a str, label: &'a str },
}

impl<'a> NodeId<'a> {
    pub(super) fn new(blank: &'a BlankNodeId, document_scope: &Iri<String>) -> Self {
        let label = blank.label();
        if blank.scope() != document_scope {
            return Self::Scoped {
                scope: blank.scope().as_str(),
                label,
            };
        }
        if NcName::is_valid(label) && !Self::looks_encoded(label) {
            Self::Plain(label)
        } else {
            Self::Label(label)
        }
    }

    fn looks_encoded(label: &str) -> bool {
        label.strip_prefix('b').is_some_and(|rest| {
            rest.bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f' | b'_'))
        })
    }

    /// Bytes this ID occupies in the document.
    pub(super) fn len(&self) -> usize {
        match self {
            Self::Plain(label) => label.len(),
            Self::Label(label) => 1 + 2 * label.len(),
            Self::Scoped { scope, label } => 2 + 2 * (scope.len() + label.len()),
        }
    }

    /// Append the ID; the caller has checked the room for [`Self::len`].
    pub(super) fn write_to(&self, output: &mut Vec<u8>) {
        match self {
            Self::Plain(label) => output.extend_from_slice(label.as_bytes()),
            Self::Label(label) => {
                output.push(b'b');
                Self::hex(label, output);
            }
            Self::Scoped { scope, label } => {
                output.push(b'b');
                Self::hex(scope, output);
                output.push(b'_');
                Self::hex(label, output);
            }
        }
    }

    fn hex(text: &str, output: &mut Vec<u8>) {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        for byte in text.bytes() {
            output.push(DIGITS[usize::from(byte >> 4)]);
            output.push(DIGITS[usize::from(byte & 15)]);
        }
    }
}
