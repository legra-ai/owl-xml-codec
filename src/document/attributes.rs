//! Element attributes, borrowed from the XML event buffer, and text checks.
use std::borrow::Cow;

use quick_xml::XmlVersion;
use quick_xml::events::BytesStart;
use quick_xml::name::{Namespace, NamespaceResolver, PrefixDeclaration, QName, ResolveResult};
use smallvec::SmallVec;

use super::frame::*;
use xml_input::Doctype;

use crate::{ElementProblem, Error, Excerpt, prefix_table::NcName};

/// The expanded name of an OWL/XML attribute; the names the codec reads
/// are told apart without comparing text again.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum AttributeName<'a> {
    Iri,
    AbbreviatedIri,
    DatatypeIri,
    OntologyIri,
    VersionIri,
    Name,
    Facet,
    Cardinality,
    NodeId,
    XmlBase,
    XmlLang,
    XsiSchemaLocation,
    /// Any other unprefixed name, which the element must not carry.
    Other(&'a str),
}

impl<'a> AttributeName<'a> {
    fn unprefixed(local: &'a str) -> Self {
        match local {
            "IRI" => Self::Iri,
            "abbreviatedIRI" => Self::AbbreviatedIri,
            "datatypeIRI" => Self::DatatypeIri,
            "ontologyIRI" => Self::OntologyIri,
            "versionIRI" => Self::VersionIri,
            "name" => Self::Name,
            "facet" => Self::Facet,
            "cardinality" => Self::Cardinality,
            "nodeID" => Self::NodeId,
            other => Self::Other(other),
        }
    }

    const fn as_str(self) -> &'a str {
        match self {
            Self::Iri => "IRI",
            Self::AbbreviatedIri => "abbreviatedIRI",
            Self::DatatypeIri => "datatypeIRI",
            Self::OntologyIri => "ontologyIRI",
            Self::VersionIri => "versionIRI",
            Self::Name => "name",
            Self::Facet => "facet",
            Self::Cardinality => "cardinality",
            Self::NodeId => "nodeID",
            Self::XmlBase => "xml:base",
            Self::XmlLang => "xml:lang",
            Self::XsiSchemaLocation => "xsi:schemaLocation",
            Self::Other(name) => name,
        }
    }
}

/// One attribute of the current element under its expanded OWL/XML name.
struct Attribute<'a> {
    name: AttributeName<'a>,
    value: Cow<'a, str>,
}

/// The ordinary attributes of one element, borrowed from the XML event
/// buffer. A value is owned only when attribute normalization changed it.
pub(super) struct Attributes<'a> {
    // bounded: the attributes of one element, capped by the per-event input
    // budget; up to two are stored inline without allocation.
    entries: SmallVec<[Attribute<'a>; 2]>,
    /// Whether the element declares namespaces and so opened a resolver scope.
    scoped: bool,
    /// How many bytes entities add to the names of those namespaces.
    added_to_namespaces: usize,
}

/// The form of a raw attribute name, found with one scan for its colon.
#[derive(Clone, Copy)]
enum KeyForm<'a> {
    /// An `xmlns` or `xmlns:prefix` namespace declaration.
    Binding(PrefixDeclaration<'a>),
    /// A name without a prefix: its local part.
    Unprefixed(&'a str),
    /// A name with a prefix other than `xmlns`.
    Prefixed,
}

impl<'a> KeyForm<'a> {
    fn of(key: QName<'a>) -> Self {
        let raw = key.into_inner();
        match memchr::memchr(b':', raw.as_bytes()) {
            None if raw == "xmlns" => Self::Binding(PrefixDeclaration::Default),
            None => Self::Unprefixed(raw),
            Some(colon) if &raw[..colon] == "xmlns" => {
                Self::Binding(PrefixDeclaration::Named(&raw[colon + 1..]))
            }
            Some(_) => Self::Prefixed,
        }
    }
}

impl<'a> Attributes<'a> {
    /// The number of names in [`AttributeName`] other than
    /// [`AttributeName::Other`]. An element with more attributes has one
    /// that no element may carry.
    const MAX_NAMES: usize = 12;

    pub(super) fn new() -> Self {
        Self {
            entries: SmallVec::new(),
            scoped: false,
            added_to_namespaces: 0,
        }
    }

    /// Refuse another attribute beside `prefixed` ones when there are as many
    /// as there are names.
    #[cold]
    fn check_count(&self, prefixed: usize, name: &str) -> Result<(), Error> {
        if self.entries.len() + prefixed >= Self::MAX_NAMES {
            return Err(ElementProblem::UnknownAttribute(Excerpt::new(name)).into());
        }
        Ok(())
    }

    /// Read the attributes of `element` into this empty set, installing its
    /// namespace declarations in `resolver`.
    pub(super) fn read(
        &mut self,
        resolver: &mut NamespaceResolver,
        element: &'a BytesStart<'_>,
        entities: Option<&Doctype>,
        limit: usize,
    ) -> Result<(), Error> {
        // bounded: the prefixed attributes and the namespace declarations of
        // one element, capped by the per-event input budget; a few are
        // stored inline.
        let mut prefixed: SmallVec<[(QName<'a>, Cow<'a, str>); 2]> = SmallVec::new();
        let mut bindings: SmallVec<[QName<'a>; 2]> = SmallVec::new();
        let mut expanded = 0usize;
        // Duplicate raw names are refused here, without the tokenizer's
        // per-element allocation for the same check: an unprefixed name is
        // compared by its classified name, the others among their own kind.
        let mut attributes = element.attributes();
        attributes.with_checks(false);
        for attr in attributes {
            let attr = attr.map_err(|_| ElementProblem::InvalidTag)?;
            let mut added = 0;
            let value = if let Some(entities) = entities {
                added = entities.added_bytes(&attr.value);
                expanded = expanded
                    .saturating_add(attr.value.len())
                    .saturating_add(added);
                if expanded > limit {
                    return Err(Error::EventLimit { limit });
                }
                match entities.normalize(&attr.value)? {
                    Cow::Owned(value) => Cow::Owned(value),
                    Cow::Borrowed(_) => attr.value,
                }
            } else {
                attr.normalized_value(XmlVersion::Explicit1_0)?
            };
            check_text(&value)?;
            let form = KeyForm::of(attr.key);
            if let KeyForm::Binding(prefix) = form {
                if bindings.contains(&attr.key) {
                    return Err(ElementProblem::RepeatedAttribute(Excerpt::new(
                        attr.key.into_inner(),
                    ))
                    .into());
                }
                bindings.push(attr.key);
                self.added_to_namespaces += added;
                if let PrefixDeclaration::Named(name) = prefix
                    && (!NcName::is_valid(name) || value.is_empty())
                {
                    return Err(ElementProblem::NamespaceDeclaration(Excerpt::new(
                        attr.key.into_inner(),
                    ))
                    .into());
                }
                // The tokenizer's namespace reader installs raw values. Open
                // an empty scope and install normalized declarations before
                // resolving any names. An element without declarations
                // resolves in its parent's scope and opens none.
                if !std::mem::replace(&mut self.scoped, true) {
                    resolver
                        .push(&BytesStart::new(""))
                        .map_err(quick_xml::Error::from)?;
                }
                resolver
                    .add(prefix, Namespace(&value))
                    .map_err(quick_xml::Error::from)?;
            } else if let KeyForm::Unprefixed(local) = form {
                // An unprefixed attribute is in no namespace: the default
                // namespace does not apply to attributes.
                let name = AttributeName::unprefixed(local);
                if self.entries.iter().any(|entry| entry.name == name) {
                    return Err(ElementProblem::RepeatedAttribute(Excerpt::new(
                        attr.key.into_inner(),
                    ))
                    .into());
                }
                // Names that differ and are known cannot exceed the number.
                if matches!(name, AttributeName::Other(_)) {
                    self.check_count(prefixed.len(), local)?;
                }
                self.entries.push(Attribute { name, value });
            } else {
                self.check_count(prefixed.len(), attr.key.into_inner())?;
                if prefixed.iter().any(|(key, _)| *key == attr.key) {
                    return Err(ElementProblem::RepeatedAttribute(Excerpt::new(
                        attr.key.into_inner(),
                    ))
                    .into());
                }
                prefixed.push((attr.key, value));
            }
        }
        for (key, value) in prefixed.drain(..) {
            let name = Self::expanded_name(resolver, key)?;
            if self.entries.iter().any(|entry| entry.name == name) {
                return Err(
                    ElementProblem::RepeatedAttribute(Excerpt::new(key.into_inner())).into(),
                );
            }
            self.entries.push(Attribute { name, value });
        }
        Ok(())
    }

    /// The OWL/XML name of an ordinary attribute: an unprefixed local name,
    /// `xml:base`, `xml:lang` or `xsi:schemaLocation`.
    fn expanded_name(
        resolver: &NamespaceResolver,
        name: QName<'a>,
    ) -> Result<AttributeName<'a>, Error> {
        let (namespace, local) = resolver.resolve_attribute(name);
        let local = local.into_inner();
        Ok(match namespace {
            ResolveResult::Unbound if !local.contains(':') => AttributeName::unprefixed(local),
            ResolveResult::Bound(namespace) if namespace.0 == XML && local == "base" => {
                AttributeName::XmlBase
            }
            ResolveResult::Bound(namespace) if namespace.0 == XML && local == "lang" => {
                AttributeName::XmlLang
            }
            ResolveResult::Bound(namespace) if namespace.0 == XSI && local == "schemaLocation" => {
                AttributeName::XsiSchemaLocation
            }
            _ => {
                let name = Excerpt::new(name.into_inner());
                return Err(ElementProblem::UnsupportedAttribute(name).into());
            }
        })
    }

    /// Whether the element opened a namespace scope, which its end closes.
    pub(super) const fn scoped(&self) -> bool {
        self.scoped
    }

    /// How many bytes entities add to the names of the namespaces that the
    /// element declares. They are held until it is closed.
    pub(super) const fn added_to_namespaces(&self) -> usize {
        self.added_to_namespaces
    }

    pub(super) fn remove(&mut self, key: AttributeName<'_>) -> Option<Cow<'a, str>> {
        let at = self.entries.iter().position(|entry| entry.name == key)?;
        Some(self.entries.swap_remove(at).value)
    }

    pub(super) fn required(&mut self, key: AttributeName<'static>) -> Result<Cow<'a, str>, Error> {
        let Some(value) = self.remove(key) else {
            return Err(ElementProblem::MissingAttribute(key.as_str()).into());
        };
        Ok(value)
    }

    #[inline]
    pub(super) fn exhausted(self) -> Result<(), Error> {
        match self.entries.first() {
            None => Ok(()),
            Some(attribute) => Err(Self::unexpected(attribute.name)),
        }
    }

    /// The error for an attribute that nothing has read.
    #[cold]
    fn unexpected(name: AttributeName<'_>) -> Error {
        let shown = Excerpt::new(name.as_str());
        match name {
            AttributeName::XmlLang | AttributeName::XsiSchemaLocation => {
                ElementProblem::UnsupportedAttribute(shown)
            }
            _ => ElementProblem::UnknownAttribute(shown),
        }
        .into()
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
    let invalid = bytes.iter().enumerate().position(|(at, &byte)| match byte {
        b'\t' | b'\n' | b'\r' => false,
        0..0x20 => true,
        0xEF => bytes.get(at + 1) == Some(&0xBF) && matches!(bytes.get(at + 2), Some(0xBE | 0xBF)),
        _ => false,
    });
    if let Some(character) = invalid.and_then(|at| text[at..].chars().next()) {
        return Err(Error::Character(character));
    }
    Ok(())
}
