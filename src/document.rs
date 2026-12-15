use std::collections::BTreeMap;

use iri_rfc3987::{Iri, IriRef};
use owl_structural_model::{
    Axiom, ClassExpression, Entity, EntityKind, ObjectPropertyExpression, OntologyId,
};
use quick_xml::XmlVersion;
use quick_xml::events::BytesStart;
use quick_xml::name::{NamespaceResolver, ResolveResult};

use crate::{Config, Error, OntologyEvent};

pub(super) const OWL: &str = "http://www.w3.org/2002/07/owl#";
const XML: &str = "http://www.w3.org/XML/1998/namespace";
const XSI: &str = "http://www.w3.org/2001/XMLSchema-instance";

struct Frame {
    base: Iri<String>,
    kind: Kind,
}

enum Kind {
    Root(Phase),
    Prefix { name: String, iri: Iri<String> },
    Import(String),
    Declaration(Option<Entity>),
    Classes(ClassAxiom, Vec<Iri<String>>),
    PropertyCharacteristic(PropertyAxiomBuilder, Option<ObjectPropertyExpression>),
    InverseProperty(Option<Iri<String>>),
    NamedProperty(Iri<String>),
    Entity(Entity),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ClassAxiom {
    SubClassOf,
    EquivalentClasses,
    DisjointClasses,
    DisjointUnion,
}

impl ClassAxiom {
    fn new_frame(name: &str) -> Option<Kind> {
        let form = match name {
            "SubClassOf" => Self::SubClassOf,
            "EquivalentClasses" => Self::EquivalentClasses,
            "DisjointClasses" => Self::DisjointClasses,
            "DisjointUnion" => Self::DisjointUnion,
            _ => return None,
        };
        Some(Kind::Classes(form, Vec::new()))
    }

    fn finish<E>(self, operands: Vec<Iri<String>>) -> Result<Axiom, Error<E>> {
        if self == Self::SubClassOf {
            let [sub, sup]: [Iri<String>; 2] = operands
                .try_into()
                .map_err(|_| Error::Syntax("SubClassOf requires two class operands"))?;
            return Ok(Axiom::sub_class_of(
                ClassExpression::named(sub),
                ClassExpression::named(sup),
            ));
        }
        let mut operands = operands.into_iter();
        let head = if self == Self::DisjointUnion {
            Some(
                operands
                    .next()
                    .ok_or(Error::Syntax("missing DisjointUnion class"))?,
            )
        } else {
            None
        };
        let classes = operands.map(ClassExpression::named).collect();
        match head {
            Some(class) => Axiom::disjoint_union(class, classes),
            None if self == Self::EquivalentClasses => Axiom::equivalent_classes(classes),
            None => Axiom::disjoint_classes(classes),
        }
        .map_err(|_| Error::Syntax("at least two class list operands"))
    }

    fn check_operand_limit<E>(self, count: usize, limit: usize) -> Result<(), Error<E>> {
        if self == Self::SubClassOf {
            if count == 2 {
                return Err(Error::Syntax("too many axiom operands"));
            }
        } else if count.saturating_sub(usize::from(self == Self::DisjointUnion)) == limit {
            return Err(Error::ClassOperandLimit { limit });
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Phase {
    Prefix,
    Import,
    Axiom,
}

pub(crate) struct Machine<'a> {
    config: &'a Config,
    pub(crate) root_found: bool,
    frames: Vec<Frame>,
    prefixes: BTreeMap<String, Iri<String>>,
}

impl<'a> Machine<'a> {
    pub(crate) fn new(config: &'a Config) -> Self {
        Self {
            config,
            root_found: false,
            frames: Vec::new(),
            prefixes: BTreeMap::new(),
        }
    }

    pub(crate) fn start<E>(
        &mut self,
        resolver: &NamespaceResolver,
        element: &BytesStart<'_>,
    ) -> Result<Option<OntologyEvent>, Error<E>> {
        let (namespace, local) = resolver.resolve_element(element.name());
        if !matches!(namespace, ResolveResult::Bound(value) if value.0 == OWL) {
            return Err(Error::Syntax("expected an OWL namespace element"));
        }
        let mut attrs = Attributes::parse(resolver, element)?;
        let inherited = self.frames.last().map_or(&self.config.base, |f| &f.base);
        let base = match attrs.remove("xml:base") {
            Some(reference) => resolve(&reference, inherited)?,
            None => inherited.clone(),
        };
        let mut output = None;
        let kind = match self.frames.last_mut().map(|frame| &mut frame.kind) {
            None if !self.root_found && local.as_ref() == "Ontology" => {
                attrs.remove("xsi:schemaLocation");
                let ontology = attrs
                    .remove("ontologyIRI")
                    .map(|value| resolve(&value, &base))
                    .transpose()?;
                let version = attrs
                    .remove("versionIRI")
                    .map(|value| resolve(&value, &base))
                    .transpose()?;
                let identity = OntologyId::try_new(ontology, version)
                    .map_err(|_| Error::Syntax("versionIRI requires ontologyIRI"))?;
                output = Some(OntologyEvent::Ontology(identity));
                self.root_found = true;
                Kind::Root(Phase::Prefix)
            }
            None => return Err(Error::Syntax("expected exactly one Ontology root")),
            Some(Kind::Root(phase)) => {
                let (next, kind) = match local.as_ref() {
                    "Prefix" => {
                        let name = attrs.required("name")?;
                        ascii_prefix(&name)?;
                        let iri = resolve(&attrs.required("IRI")?, &base)?;
                        (Phase::Prefix, Kind::Prefix { name, iri })
                    }
                    "Import" => (Phase::Import, Kind::Import(String::new())),
                    "Declaration" => (Phase::Axiom, Kind::Declaration(None)),
                    member => (
                        Phase::Axiom,
                        ClassAxiom::new_frame(member)
                            .or_else(|| property_characteristic(member))
                            .ok_or(Error::Unsupported("ontology member"))?,
                    ),
                };
                if *phase > next {
                    return Err(Error::Syntax("out-of-order ontology member"));
                }
                *phase = next;
                kind
            }
            Some(Kind::Declaration(slot)) if slot.is_none() => {
                let kind = match local.as_ref() {
                    "Class" => EntityKind::Class,
                    "ObjectProperty" => EntityKind::ObjectProperty,
                    "DataProperty" => EntityKind::DataProperty,
                    "AnnotationProperty" => EntityKind::AnnotationProperty,
                    "NamedIndividual" => EntityKind::NamedIndividual,
                    "Datatype" => EntityKind::Datatype,
                    _ => return Err(Error::Unsupported("declaration operand")),
                };
                let iri = entity_iri(&mut attrs, &base, &self.prefixes)?;
                Kind::Entity(Entity::new(kind, iri))
            }
            Some(Kind::Classes(form, operands)) => {
                form.check_operand_limit(operands.len(), self.config.max_class_operands)?;
                if local.as_ref() != "Class" {
                    return Err(Error::Unsupported("class expression"));
                }
                let iri = entity_iri(&mut attrs, &base, &self.prefixes)?;
                Kind::Entity(Entity::class(iri))
            }
            Some(Kind::PropertyCharacteristic(_, None)) if local.as_ref() == "ObjectInverseOf" => {
                Kind::InverseProperty(None)
            }
            Some(Kind::PropertyCharacteristic(_, None) | Kind::InverseProperty(None))
                if local.as_ref() == "ObjectProperty" =>
            {
                Kind::NamedProperty(entity_iri(&mut attrs, &base, &self.prefixes)?)
            }
            Some(Kind::PropertyCharacteristic(..)) if local.as_ref() == "Annotation" => {
                return Err(Error::Unsupported("axiom annotation"));
            }
            Some(Kind::PropertyCharacteristic(..) | Kind::InverseProperty(_)) => {
                return Err(Error::Syntax(
                    "expected exactly one object property operand",
                ));
            }
            Some(Kind::Declaration(_)) => {
                return Err(Error::Syntax("too many axiom operands"));
            }
            Some(_) => return Err(Error::Syntax("unexpected nested element")),
        };
        attrs.exhausted()?;
        self.frames.push(Frame { base, kind });
        Ok(output)
    }

    pub(crate) fn end<E>(&mut self) -> Result<Option<OntologyEvent>, Error<E>> {
        let frame = self
            .frames
            .pop()
            .ok_or(Error::Syntax("unmatched end element"))?;
        let event = match frame.kind {
            Kind::Root(_) => return Ok(None),
            Kind::Prefix { name, iri } => {
                if self.prefixes.contains_key(&name) {
                    return Err(Error::Syntax("duplicate prefix declaration"));
                }
                if self.prefixes.len() == self.config.max_prefixes {
                    return Err(Error::PrefixLimit {
                        limit: self.config.max_prefixes,
                    });
                }
                self.prefixes.insert(name.clone(), iri.clone());
                OntologyEvent::Prefix { name, iri }
            }
            Kind::Import(text) => {
                OntologyEvent::Import(resolve(text.trim_matches(xml_space), &frame.base)?)
            }
            Kind::Declaration(Some(entity)) => {
                OntologyEvent::Axiom(Box::new(Axiom::declaration(entity)))
            }
            Kind::Declaration(None) => return Err(Error::Syntax("missing declaration operand")),
            Kind::Classes(form, operands) => OntologyEvent::Axiom(Box::new(form.finish(operands)?)),
            Kind::PropertyCharacteristic(build, Some(property)) => {
                OntologyEvent::Axiom(Box::new(build(property)))
            }
            Kind::PropertyCharacteristic(_, None) => {
                return Err(Error::Syntax("missing object property expression"));
            }
            Kind::InverseProperty(Some(iri)) => {
                let Some(Kind::PropertyCharacteristic(_, slot @ None)) =
                    self.frames.last_mut().map(|frame| &mut frame.kind)
                else {
                    return Err(Error::Syntax("inverse outside object property expression"));
                };
                *slot = Some(ObjectPropertyExpression::inverse_of(iri));
                return Ok(None);
            }
            Kind::InverseProperty(None) => {
                return Err(Error::Syntax("missing named property in ObjectInverseOf"));
            }
            Kind::NamedProperty(iri) => {
                match self.frames.last_mut().map(|frame| &mut frame.kind) {
                    Some(Kind::PropertyCharacteristic(_, slot @ None)) => {
                        *slot = Some(ObjectPropertyExpression::named(iri));
                    }
                    Some(Kind::InverseProperty(slot @ None)) => *slot = Some(iri),
                    _ => return Err(Error::Syntax("unexpected named object property")),
                }
                return Ok(None);
            }
            Kind::Entity(entity) => {
                match self.frames.last_mut().map(|frame| &mut frame.kind) {
                    Some(Kind::Declaration(slot)) => *slot = Some(entity),
                    Some(Kind::Classes(_, operands)) => operands.push(entity.iri().clone()),
                    _ => return Err(Error::Syntax("entity outside axiom")),
                }
                return Ok(None);
            }
        };
        Ok(Some(event))
    }

    pub(crate) fn in_import(&self) -> bool {
        matches!(
            self.frames.last(),
            Some(Frame {
                kind: Kind::Import(_),
                ..
            })
        )
    }

    pub(crate) fn closed(&self) -> bool {
        self.root_found && self.frames.is_empty()
    }

    pub(crate) fn append<E>(&mut self, text: &str) -> Result<(), Error<E>> {
        check_text(text)?;
        if let Some(Frame {
            kind: Kind::Import(content),
            ..
        }) = self.frames.last_mut()
        {
            if text.len() > self.config.max_event_bytes - content.len() {
                return Err(Error::ImportLimit {
                    limit: self.config.max_event_bytes,
                });
            }
            content.push_str(text);
        } else if !text.chars().all(xml_space) {
            return Err(Error::Syntax("unexpected ontology text"));
        }
        Ok(())
    }
}

type PropertyAxiomBuilder = fn(ObjectPropertyExpression) -> Axiom;

fn property_characteristic(tag: &str) -> Option<Kind> {
    let build: PropertyAxiomBuilder = match tag {
        "FunctionalObjectProperty" => Axiom::functional_object_property,
        "InverseFunctionalObjectProperty" => Axiom::inverse_functional_object_property,
        "ReflexiveObjectProperty" => Axiom::reflexive_object_property,
        "IrreflexiveObjectProperty" => Axiom::irreflexive_object_property,
        "SymmetricObjectProperty" => Axiom::symmetric_object_property,
        "AsymmetricObjectProperty" => Axiom::asymmetric_object_property,
        "TransitiveObjectProperty" => Axiom::transitive_object_property,
        _ => return None,
    };
    Some(Kind::PropertyCharacteristic(build, None))
}

#[derive(Default)]
struct Attributes(BTreeMap<String, String>);

impl Attributes {
    fn parse<E>(resolver: &NamespaceResolver, element: &BytesStart<'_>) -> Result<Self, Error<E>> {
        let mut result = Self::default();
        for attr in element.attributes() {
            let attr = attr.map_err(|_| Error::Syntax("invalid XML attribute"))?;
            if attr.key.as_namespace_binding().is_some() {
                check_text(&attr.value)?;
                if attr.value.contains('&') {
                    return Err(Error::Unsupported("escaped namespace name"));
                }
                continue;
            }
            let (namespace, local) = resolver.resolve_attribute(attr.key);
            let key = match namespace {
                ResolveResult::Unbound if !local.as_ref().contains(':') => {
                    local.as_ref().to_owned()
                }
                ResolveResult::Bound(namespace)
                    if namespace.0 == XML && local.as_ref() == "base" =>
                {
                    "xml:base".to_owned()
                }
                ResolveResult::Bound(namespace)
                    if namespace.0 == XSI && local.as_ref() == "schemaLocation" =>
                {
                    "xsi:schemaLocation".to_owned()
                }
                _ => return Err(Error::Unsupported("namespaced attribute")),
            };
            let value = attr.normalized_value(XmlVersion::Explicit1_0)?;
            check_text(&value)?;
            if result.0.insert(key, value.into_owned()).is_some() {
                return Err(Error::Syntax("duplicate expanded attribute name"));
            }
        }
        Ok(result)
    }

    fn remove(&mut self, key: &str) -> Option<String> {
        self.0.remove(key)
    }

    fn required<E>(&mut self, key: &str) -> Result<String, Error<E>> {
        self.remove(key)
            .ok_or(Error::Syntax("missing required attribute"))
    }

    fn exhausted<E>(self) -> Result<(), Error<E>> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(Error::Unsupported("attribute"))
        }
    }
}

fn entity_iri<E>(
    attrs: &mut Attributes,
    base: &Iri<String>,
    prefixes: &BTreeMap<String, Iri<String>>,
) -> Result<Iri<String>, Error<E>> {
    match (attrs.remove("IRI"), attrs.remove("abbreviatedIRI")) {
        (Some(reference), None) => resolve(&reference, base),
        (None, Some(curie)) => {
            let (prefix, suffix) = curie
                .split_once(':')
                .ok_or(Error::Syntax("expected prefix separator"))?;
            let namespace = prefixes
                .get(prefix)
                .ok_or(Error::Syntax("undeclared prefix"))?;
            ascii_local(suffix)?;
            Iri::parse_owned(format!("{namespace}{suffix}"))
                .map_err(|_| Error::Syntax("invalid expanded IRI"))
        }
        _ => Err(Error::Syntax(
            "exactly one of IRI or abbreviatedIRI is required",
        )),
    }
}

pub(super) fn ascii_prefix<E>(name: &str) -> Result<(), Error<E>> {
    if name.is_empty() {
        return Ok(());
    }
    if !name.is_ascii() {
        return Err(Error::Unsupported("non-ASCII prefix"));
    }
    let mut bytes = name.bytes();
    if !bytes.next().is_some_and(|b| b.is_ascii_alphabetic())
        || !bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        || name.ends_with('.')
    {
        return Err(Error::Syntax("invalid prefix name"));
    }
    Ok(())
}

fn ascii_local<E>(name: &str) -> Result<(), Error<E>> {
    if name.is_empty() {
        return Ok(());
    }
    if !name.is_ascii() {
        return Err(Error::Unsupported("non-ASCII abbreviated IRI"));
    }
    let mut bytes = name.bytes();
    if !bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_')
        || !bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        || name.ends_with('.')
    {
        return Err(Error::Syntax("invalid abbreviated IRI local part"));
    }
    Ok(())
}

fn resolve<E>(value: &str, base: &Iri<String>) -> Result<Iri<String>, Error<E>> {
    IriRef::parse(value.trim_matches(xml_space))
        .map_err(|_| Error::Syntax("invalid IRI reference"))?
        .resolve_against(base)
        .map_err(|_| Error::Syntax("IRI reference could not be resolved"))
}

fn xml_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

pub(crate) fn check_text<E>(text: &str) -> Result<(), Error<E>> {
    if text.chars().any(|c| !matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..='\u{10ffff}')) {
        return Err(Error::Syntax("invalid XML 1.0 character"));
    }
    Ok(())
}
