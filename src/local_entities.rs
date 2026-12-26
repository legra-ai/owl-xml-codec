//! The entities and attributes declared in the DOCTYPE.

mod attribute_lists;
mod cursor;
mod declarations;
mod expansion;
#[cfg(test)]
mod tests;

use std::borrow::Cow;
use std::collections::BTreeMap;

use quick_xml::XmlVersion;
use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::BytesStart;
use quick_xml::events::attributes::Attribute;

use crate::prefix_table::NcName;

use crate::Error;
use crate::document::{check_text, xml_space};
use attribute_lists::AttributeLists;
use declarations::Declarations;
use expansion::{Entity, Expansion, character_reference};

/// What the internal subset declares: general entities whose replacement
/// text is character data, possibly built from references, and attributes
/// with a default or a type other than `CDATA`. Nothing external is ever
/// fetched, and parameter entities are not read. A declaration that cannot be
/// used is an error only where the document uses it. Expansion depth, the
/// total replacement text and what references and defaults add to the
/// document are bounded by fixed limits.
#[derive(Default)]
pub(crate) struct LocalEntities {
    // bounded: total replacement text capped by `expansion::MAX_EXPANDED_BYTES`.
    entities: BTreeMap<String, Entity>,
    attributes: AttributeLists,
    /// Whether an external subset or a parameter entity was not read, which
    /// may declare more.
    incomplete: bool,
    /// The name of the document element.
    pub(crate) root: String,
}

impl LocalEntities {
    /// Parse the content of one `<!DOCTYPE ...>` event; `standalone` tells
    /// whether the XML declaration calls the document that.
    pub(crate) fn parse(input: &str, standalone: bool) -> Result<Self, Error> {
        check_text(input)?;
        let declarations = Declarations::parse(input, standalone)?;
        let mut entities = Self {
            entities: Expansion::new(&declarations.entities).expand_all()?,
            incomplete: declarations.incomplete,
            root: declarations.root.to_owned(),
            ..Self::default()
        };
        entities.attributes = AttributeLists::new(&declarations.attributes, &entities)?;
        Ok(entities)
    }

    /// The error for a reference to an entity that is not declared.
    fn undeclared(&self) -> Error {
        if self.incomplete {
            Error::ExternalSubset
        } else {
            Error::Syntax("undeclared XML entity")
        }
    }

    /// The text of a declared entity.
    fn declared(&self, name: &str) -> Result<&expansion::Replacement, Error> {
        match self.entities.get(name) {
            Some(Entity::Text(replacement)) => Ok(replacement),
            Some(Entity::Markup) => Err(Error::Unsupported("XML entity with markup in its text")),
            Some(Entity::External(name)) => Err(Error::ExternalEntity {
                name: name.to_string(),
            }),
            Some(Entity::Undeclared) | None => Err(self.undeclared()),
        }
    }

    /// The replacement of a reference in text.
    pub(crate) fn expand(&self, name: &str) -> Result<&str, Error> {
        match resolve_predefined_entity(name) {
            Some(replacement) => Ok(replacement),
            None => Ok(&self.declared(name)?.text),
        }
    }

    /// The start tag `element` with the attributes that the DOCTYPE gives it,
    /// and how many bytes that adds; `None` if it gives none.
    pub(crate) fn complete(
        &self,
        element: &BytesStart<'_>,
        limit: usize,
    ) -> Result<Option<(BytesStart<'static>, usize)>, Error> {
        if self.attributes.is_empty() {
            return Ok(None);
        }
        self.attributes.complete(element, self, limit)
    }

    /// How many bytes longer `replacement` is than the reference to a name of
    /// `name` bytes.
    const fn growth(name: usize, replacement: &str) -> usize {
        replacement.len().saturating_sub(name + "&;".len())
    }

    /// The normalized value of an attribute, expanding character, predefined
    /// and declared entities.
    pub(crate) fn normalize<'a>(&self, attr: &Attribute<'a>) -> Result<Cow<'a, str>, Error> {
        if (self.entities.is_empty() && !self.incomplete) || !attr.value.contains('&') {
            return Ok(attr.normalized_value(XmlVersion::Explicit1_0)?);
        }
        self.normalized(&attr.value).map(Cow::Owned)
    }

    /// The normalized value written as `raw` in an attribute.
    ///
    /// Here and not in quick-xml, which reads a replacement text again: the
    /// references in these are resolved, so their `&` is a character.
    fn normalized(&self, raw: &str) -> Result<String, Error> {
        let mut value = String::with_capacity(raw.len());
        let mut rest = raw;
        while let Some((before, after)) = rest.split_once('&') {
            push_spaced(&mut value, &before.replace("\r\n", "\n"));
            let (reference, tail) = after
                .split_once(';')
                .ok_or(Error::Syntax("unterminated XML entity reference"))?;
            if let Some(number) = reference.strip_prefix('#') {
                value.push(character_reference(number)?);
            } else if let Some(predefined) = resolve_predefined_entity(reference) {
                value.push_str(predefined);
            } else {
                value.push_str(self.declared(reference)?.attribute());
            }
            rest = tail;
        }
        push_spaced(&mut value, &rest.replace("\r\n", "\n"));
        Ok(value)
    }

    /// What the references in `value` add to it.
    pub(crate) fn added_bytes(&self, value: &[u8]) -> usize {
        let mut bytes = 0usize;
        for reference in value.split(|&byte| byte == b'&').skip(1) {
            let Some(end) = reference.iter().position(|&byte| byte == b';') else {
                continue;
            };
            if let Ok(name) = std::str::from_utf8(&reference[..end])
                && let Some(Entity::Text(replacement)) = self.entities.get(name)
            {
                bytes = bytes.saturating_add(Self::growth(end, &replacement.text));
            }
        }
        bytes
    }
}

/// Check that `name` is an XML name with at most one colon in it.
fn check_qualified(name: &str) -> Result<(), Error> {
    let valid = match name.split_once(':') {
        Some((prefix, local)) => NcName::is_valid(prefix) && NcName::is_valid(local),
        None => NcName::is_valid(name),
    };
    if valid {
        Ok(())
    } else {
        Err(Error::Syntax("invalid XML name in the DOCTYPE"))
    }
}

/// Append `text` with a space for each tab and line end.
fn push_spaced(value: &mut String, text: &str) {
    value.extend(text.chars().map(|c| if xml_space(c) { ' ' } else { c }));
}
