//! Element attributes, IRI resolution and text checks.
use std::collections::BTreeMap;

use iri_rfc3987::{Iri, IriRef};
use quick_xml::XmlVersion;
use quick_xml::events::BytesStart;
use quick_xml::name::{Namespace, NamespaceResolver, PrefixDeclaration, ResolveResult};

use super::frame::*;
use crate::{
    Error,
    local_entities::LocalEntities,
    prefix_table::{NcName, PrefixTable},
};

#[derive(Default)]
pub(super) struct Attributes(pub(super) BTreeMap<String, String>);

impl Attributes {
    pub(super) fn parse(
        resolver: &mut NamespaceResolver,
        element: &BytesStart<'_>,
        entities: Option<&LocalEntities>,
        limit: usize,
    ) -> Result<Self, Error> {
        // The tokenizer's namespace reader installs raw values. Start an empty
        // scope and install normalized declarations before resolving any names.
        resolver
            .push(&BytesStart::new(""))
            .map_err(quick_xml::Error::from)?;
        let mut ordinary = Vec::new();
        let mut expanded = 0usize;
        for attr in element.attributes() {
            let attr = attr.map_err(|_| Error::Syntax("invalid XML attribute"))?;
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
                ordinary.push((attr.key, value));
            }
        }
        let mut result = Self::default();
        for (name, value) in ordinary {
            let (namespace, local) = resolver.resolve_attribute(name);
            let key = match namespace {
                ResolveResult::Unbound if !local.as_ref().contains(':') => {
                    local.as_ref().to_owned()
                }
                ResolveResult::Bound(namespace)
                    if namespace.0 == XML && matches!(local.as_ref(), "base" | "lang") =>
                {
                    format!("xml:{}", local.as_ref())
                }
                ResolveResult::Bound(namespace)
                    if namespace.0 == XSI && local.as_ref() == "schemaLocation" =>
                {
                    "xsi:schemaLocation".to_owned()
                }
                _ => return Err(Error::Unsupported("namespaced attribute")),
            };
            if result.0.insert(key, value.into_owned()).is_some() {
                return Err(Error::Syntax("duplicate expanded attribute name"));
            }
        }
        Ok(result)
    }

    pub(super) fn remove(&mut self, key: &str) -> Option<String> {
        self.0.remove(key)
    }

    pub(super) fn required(&mut self, key: &str) -> Result<String, Error> {
        self.remove(key)
            .ok_or(Error::Syntax("missing required attribute"))
    }

    pub(super) fn exhausted(self) -> Result<(), Error> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(Error::Unsupported("attribute"))
        }
    }
}

pub(super) fn literal_frame(attrs: &mut Attributes, base: &Iri<String>) -> Result<Kind, Error> {
    let datatype = attrs
        .remove("datatypeIRI")
        .map(|value| resolve(&value, base))
        .transpose()?;
    let language = attrs.remove("xml:lang");
    if datatype.is_some() && language.is_some() {
        return Err(Error::Syntax("literal datatype and language conflict"));
    }
    Ok(Kind::TextValue(
        TextKind::Literal { datatype, language },
        String::new(),
    ))
}

pub(super) fn entity_iri(
    attrs: &mut Attributes,
    base: &Iri<String>,
    prefixes: &PrefixTable,
) -> Result<Iri<String>, Error> {
    match (attrs.remove("IRI"), attrs.remove("abbreviatedIRI")) {
        (Some(reference), None) => resolve(&reference, base),
        (None, Some(abbreviated)) => prefixes.expand(&abbreviated).map_err(Error::AbbreviatedIri),
        _ => Err(Error::Syntax(
            "exactly one of IRI or abbreviatedIRI is required",
        )),
    }
}

pub(super) fn resolve(value: &str, base: &Iri<String>) -> Result<Iri<String>, Error> {
    IriRef::parse(value.trim_matches(xml_space))
        .map_err(|_| Error::Syntax("invalid IRI reference"))?
        .resolve_against(base)
        .map_err(|_| Error::Syntax("IRI reference could not be resolved"))
}

pub(crate) fn xml_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

pub(crate) fn check_text(text: &str) -> Result<(), Error> {
    if text.chars().any(|c| !matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..='\u{10ffff}')) {
        return Err(Error::Syntax("invalid XML 1.0 character"));
    }
    Ok(())
}
