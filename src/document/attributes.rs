//! Element attributes, borrowed from the XML event buffer, and text checks.
use std::borrow::Cow;

use quick_xml::XmlVersion;
use quick_xml::events::BytesStart;
use quick_xml::name::{Namespace, NamespaceResolver, PrefixDeclaration, QName, ResolveResult};
use smallvec::SmallVec;

use super::frame::*;
use crate::{Error, local_entities::LocalEntities, prefix_table::NcName};

/// One attribute of the current element under its expanded OWL/XML name.
struct Attribute<'a> {
    name: &'a str,
    value: Cow<'a, str>,
}

/// The ordinary attributes of one element, borrowed from the XML event
/// buffer. A value is owned only when attribute normalization changed it.
#[derive(Default)]
pub(super) struct Attributes<'a> {
    // bounded: the attributes of one element, capped by the per-event input
    // budget; up to four are stored inline without allocation.
    entries: SmallVec<[Attribute<'a>; 4]>,
}

impl<'a> Attributes<'a> {
    pub(super) fn parse(
        resolver: &mut NamespaceResolver,
        element: &'a BytesStart<'_>,
        entities: Option<&LocalEntities>,
        limit: usize,
    ) -> Result<Self, Error> {
        // The tokenizer's namespace reader installs raw values. Start an empty
        // scope and install normalized declarations before resolving any names.
        resolver
            .push(&BytesStart::new(""))
            .map_err(quick_xml::Error::from)?;
        // bounded: the attributes of one element, capped by the per-event
        // input budget; up to eight are stored inline.
        let mut seen: SmallVec<[QName<'a>; 8]> = SmallVec::new();
        let mut pending: SmallVec<[(QName<'a>, Cow<'a, str>); 4]> = SmallVec::new();
        let mut expanded = 0usize;
        // Duplicate raw names are refused below without the tokenizer's
        // per-element allocation for the same check.
        let mut attributes = element.attributes();
        attributes.with_checks(false);
        for attr in attributes {
            let attr = attr.map_err(|_| Error::Syntax("invalid XML attribute"))?;
            if seen.contains(&attr.key) {
                return Err(Error::Syntax("invalid XML attribute"));
            }
            seen.push(attr.key);
            let value = if let Some(entities) = entities {
                expanded = expanded.saturating_add(entities.attribute_bytes(attr.value.as_bytes()));
                if expanded > limit {
                    return Err(Error::EventLimit { limit });
                }
                attr.normalized_value_with(XmlVersion::Explicit1_0, 1, |name| {
                    quick_xml::escape::resolve_predefined_entity(name)
                        .or_else(|| entities.get(name))
                })?
            } else {
                attr.normalized_value(XmlVersion::Explicit1_0)?
            };
            check_text(&value)?;
            if let Some(prefix) = attr.key.as_namespace_binding() {
                if let PrefixDeclaration::Named(name) = prefix
                    && (!NcName::is_valid(name) || value.is_empty())
                {
                    return Err(Error::Syntax("invalid prefixed namespace binding"));
                }
                resolver
                    .add(prefix, Namespace(&value))
                    .map_err(quick_xml::Error::from)?;
            } else {
                pending.push((attr.key, value));
            }
        }
        let mut result = Self::default();
        for (name, value) in pending {
            let name = Self::expanded_name(resolver, name)?;
            if result.entries.iter().any(|entry| entry.name == name) {
                return Err(Error::Syntax("duplicate expanded attribute name"));
            }
            result.entries.push(Attribute { name, value });
        }
        Ok(result)
    }

    /// The OWL/XML name of an ordinary attribute: an unprefixed local name,
    /// `xml:base`, `xml:lang` or `xsi:schemaLocation`.
    fn expanded_name(resolver: &NamespaceResolver, name: QName<'a>) -> Result<&'a str, Error> {
        let (namespace, local) = resolver.resolve_attribute(name);
        let local = local.into_inner();
        Ok(match namespace {
            ResolveResult::Unbound if !local.contains(':') => local,
            ResolveResult::Bound(namespace) if namespace.0 == XML && local == "base" => "xml:base",
            ResolveResult::Bound(namespace) if namespace.0 == XML && local == "lang" => "xml:lang",
            ResolveResult::Bound(namespace) if namespace.0 == XSI && local == "schemaLocation" => {
                "xsi:schemaLocation"
            }
            _ => return Err(Error::Unsupported("namespaced attribute")),
        })
    }

    pub(super) fn remove(&mut self, key: &str) -> Option<Cow<'a, str>> {
        let at = self.entries.iter().position(|entry| entry.name == key)?;
        Some(self.entries.swap_remove(at).value)
    }

    pub(super) fn required(&mut self, key: &str) -> Result<Cow<'a, str>, Error> {
        self.remove(key)
            .ok_or(Error::Syntax("missing required attribute"))
    }

    pub(super) fn exhausted(self) -> Result<(), Error> {
        if self.entries.is_empty() {
            Ok(())
        } else {
            Err(Error::Unsupported("attribute"))
        }
    }
}

pub(crate) fn xml_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

pub(crate) fn check_text(text: &str) -> Result<(), Error> {
    // XML 1.0 `Char` excludes C0 controls other than tab, LF and CR, the
    // surrogates (which `str` cannot hold) and U+FFFE / U+FFFF, encoded
    // as EF BF BE / EF BF BF. Every other scalar value is allowed.
    let bytes = text.as_bytes();
    let invalid = bytes.iter().enumerate().any(|(at, &byte)| match byte {
        b'\t' | b'\n' | b'\r' => false,
        0..0x20 => true,
        0xEF => bytes.get(at + 1) == Some(&0xBF) && matches!(bytes.get(at + 2), Some(0xBE | 0xBF)),
        _ => false,
    });
    if invalid {
        return Err(Error::Syntax("invalid XML 1.0 character"));
    }
    Ok(())
}
