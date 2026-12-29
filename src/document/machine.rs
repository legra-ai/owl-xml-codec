//! The element state machine that turns XML events into ontology events.

use owl_structural_model::{
    AnnotationSubject, AnnotationValue, AxiomAnnotations, ClassExpression, DataRange,
    ObjectPropertyExpression, OntologyId,
};
use quick_xml::events::BytesStart;
use quick_xml::name::NamespaceResolver;

use super::attributes::*;
use super::bases::{Base, Bases};
use super::element_names::ElementNames;
use super::frame::*;
use super::property_axiom::*;
use super::terms::Terms;
use xml_input::Doctype;

use crate::{Config, ElementProblem, Error, Excerpt, OntologyEvent};

pub(crate) struct Machine {
    pub(crate) config: Config,
    pub(crate) root_found: bool,
    // bounded: one frame per open element, capped by the nesting depth limit;
    // frames hold the one axiom under construction, capped by the axiom node limit.
    pub(super) frames: Vec<Frame>,
    pub(crate) terms: Terms,
    pub(super) bases: Bases,
    pub(super) axiom_nodes: usize,
    pub(super) element_names: ElementNames,
    /// The ontology event completed by the last XML event, if any.
    pub(crate) output: Option<OntologyEvent>,
}

impl Machine {
    /// The start tag with the attributes that a DOCTYPE gives it, which count
    /// as text of the axiom.
    pub(crate) fn complete<'e>(
        &mut self,
        entities: &mut Doctype,
        element: BytesStart<'e>,
    ) -> Result<BytesStart<'e>, Error> {
        if !entities.has_attributes() {
            return Ok(element);
        }
        let limit = self.config.max_event_bytes;
        let name = element.name().0;
        let attributes = element.attributes().map(|attr| {
            let attr = attr.map_err(|_| Error::from(ElementProblem::InvalidTag).about(name))?;
            Ok::<_, Error>((attr.key.0, attr.value))
        });
        let Some(tag) = entities.complete(name, attributes, limit)? else {
            return Ok(element);
        };
        self.terms.text.charge(tag.added)?;
        Ok(BytesStart::from_content(tag.content, name.len()))
    }

    /// Open a start tag's element.
    pub(crate) fn start(
        &mut self,
        resolver: &mut NamespaceResolver,
        element: &BytesStart<'_>,
        entities: Option<&Doctype>,
    ) -> Result<(), Error> {
        let frame = self.open(resolver, element, entities)?;
        self.frames.push(frame);
        Ok(())
    }

    /// Open and close an empty-element tag's element, without stacking it.
    pub(crate) fn empty(
        &mut self,
        resolver: &mut NamespaceResolver,
        element: &BytesStart<'_>,
        entities: Option<&Doctype>,
    ) -> Result<(), Error> {
        let frame = self.open(resolver, element, entities)?;
        self.finish(frame, resolver, element.name().0)
    }

    /// Whether the next element is the root or a member of it, with which an
    /// ontology event starts.
    #[inline]
    pub(crate) fn starts_event(&self) -> bool {
        self.frames.len() <= 1
    }

    /// The frame of an element opened beneath the open frames.
    fn open(
        &mut self,
        resolver: &mut NamespaceResolver,
        element: &BytesStart<'_>,
        entities: Option<&Doctype>,
    ) -> Result<Frame, Error> {
        self.classify(resolver, element, entities)
            .map_err(|error| error.about(element.name().0))
    }

    #[inline]
    fn classify(
        &mut self,
        resolver: &mut NamespaceResolver,
        element: &BytesStart<'_>,
        entities: Option<&Doctype>,
    ) -> Result<Frame, Error> {
        if self.frames.len() >= self.config.max_depth {
            return Err(Error::DepthLimit {
                limit: self.config.max_depth,
            });
        }
        let mut attrs = Attributes::new();
        attrs.read(resolver, element, entities, self.config.max_event_bytes)?;
        if attrs.scoped() {
            self.element_names.scope_changed();
        }
        let local = self
            .element_names
            .owl_local(resolver, element.name(), !self.root_found)?;
        if self.frames.len() == 1 {
            self.axiom_nodes = 0;
            self.terms.text.begin_axiom()?;
        }
        self.terms.text.charge(attrs.added_to_namespaces())?;
        let own_base = attrs
            .remove(AttributeName::XmlBase)
            .map(|reference| self.own_base(&reference))
            .transpose()?;
        let base = own_base.as_ref().unwrap_or_else(|| self.bases.current());
        if self.axiom_nodes == self.config.max_axiom_nodes {
            return Err(Error::AxiomNodeLimit {
                limit: self.config.max_axiom_nodes,
            });
        }
        self.axiom_nodes += 1;
        let annotation = local == "Annotation";
        let can_annotate = self.frames.last().is_some_and(|f| {
            matches!(
                f.kind,
                Kind::Declaration(_)
                    | Kind::Classes(..)
                    | Kind::Key { .. }
                    | Kind::Properties(_)
                    | Kind::IndividualRelation { .. }
                    | Kind::DataAssertion(..)
                    | Kind::DataPropertyDomain(..)
                    | Kind::FunctionalDataProperty(..)
                    | Kind::ClassAssertion(..)
                    | Kind::RangeAxiom { .. }
                    | Kind::DataRelation(..)
                    | Kind::Annotation { .. }
                    | Kind::AnnotationAssertion { .. }
                    | Kind::AnnotationRelation(..)
            )
        });
        let kind = if annotation && can_annotate {
            if self.frames.last().unwrap().operands_started {
                return Err(ElementProblem::AnnotationTooLate.into());
            }
            Kind::Annotation {
                property: None,
                value: None,
            }
        } else {
            if can_annotate {
                self.frames.last_mut().unwrap().operands_started = true;
            }
            match self.frames.last_mut().map(|frame| &mut frame.kind) {
                None if !self.root_found && local == "Ontology" => {
                    attrs.remove(AttributeName::XsiSchemaLocation);
                    let ontology = attrs
                        .remove(AttributeName::OntologyIri)
                        .map(|value| self.terms.resolve_kept(&value, base))
                        .transpose()?;
                    let version = attrs
                        .remove(AttributeName::VersionIri)
                        .map(|value| self.terms.resolve_kept(&value, base))
                        .transpose()?;
                    let identity = OntologyId::try_new(ontology, version)
                        .map_err(|_| ElementProblem::VersionWithoutOntology)?;
                    self.output = Some(OntologyEvent::Ontology(identity));
                    self.root_found = true;
                    Kind::Root(Phase::Prefix)
                }
                None if self.root_found => {
                    return Err(Error::Syntax("there is another element after the ontology"));
                }
                None => return Err(ElementProblem::NotOntology.into()),
                Some(Kind::Root(phase)) => {
                    let (next, kind) = Phase::member(local, &mut attrs, base, &mut self.terms)?;
                    if *phase > next {
                        return Err(ElementProblem::TooLate.into());
                    }
                    *phase = next;
                    kind
                }
                Some(parent) => {
                    parent.child(local, &mut attrs, base, &mut self.terms, &self.config)?
                }
            }
        };
        let scoped = attrs.scoped();
        attrs.exhausted()?;
        if let Some(base) = own_base {
            self.bases.enter(self.frames.len(), base);
        }
        Ok(Frame {
            kind,
            annotations: Vec::new(),
            operands_started: false,
            scoped,
        })
    }

    /// The IRI of an `xml:base` attribute. Nested ones could otherwise grow
    /// with every level.
    fn own_base(&mut self, reference: &str) -> Result<Base, Error> {
        let limit = self.config.max_event_bytes;
        let base = self.bases.current().nested(reference)?;
        if base.iri_bytes() > limit {
            return Err(Error::BaseLimit { limit });
        }
        self.terms.text.charge(base.bytes())?;
        Ok(base)
    }

    pub(crate) fn end(
        &mut self,
        resolver: &mut NamespaceResolver,
        name: &str,
    ) -> Result<(), Error> {
        let Some(frame) = self.frames.pop() else {
            return Err(Error::Syntax("unmatched end element"));
        };
        self.finish(frame, resolver, name)
    }

    /// Complete the frame of the element that just ended, which is no
    /// longer stacked.
    #[inline]
    fn finish(
        &mut self,
        frame: Frame,
        resolver: &mut NamespaceResolver,
        name: &str,
    ) -> Result<(), Error> {
        let scoped = frame.scoped;
        let event = self.close(frame.kind, AxiomAnnotations::new(frame.annotations));
        self.bases.leave(self.frames.len());
        if scoped {
            self.element_names.scope_changed();
            resolver.pop();
        }
        event.map_err(|error| error.about(name))
    }

    /// Emit a completed event; an axiom receives its annotations.
    pub(super) fn emit(&mut self, event: OntologyEvent, annotations: AxiomAnnotations) {
        self.output = Some(match event {
            OntologyEvent::Axiom(axiom) if !annotations.is_empty() => {
                OntologyEvent::Axiom(Box::new(axiom.with_annotations(annotations)))
            }
            other => other,
        });
    }

    pub(super) fn push_range(&mut self, range: DataRange) -> Result<(), Error> {
        match self.frames.last_mut().map(|frame| &mut frame.kind) {
            Some(Kind::RangeAxiom {
                range: slot @ None, ..
            }) => *slot = Some(Box::new(range)),
            Some(
                Kind::DataRangeRestriction {
                    range: slot @ None, ..
                }
                | Kind::DataCardinality(_, Some(_), slot @ None),
            ) => *slot = Some(Box::new(range)),
            Some(Kind::CompoundRange(_, operands)) => operands.push(range),
            _ => return Err(Error::Syntax("data range outside range expression")),
        }
        Ok(())
    }

    pub(super) fn push_property(
        &mut self,
        property: ObjectPropertyExpression,
    ) -> Result<(), Error> {
        match self.frames.last_mut().map(|frame| &mut frame.kind) {
            Some(Kind::Properties(axiom)) => axiom.push(property),
            Some(Kind::Key { objects, .. }) => {
                objects.push(property);
                Ok(())
            }
            Some(
                Kind::ValueRestriction {
                    property: slot @ None,
                    ..
                }
                | Kind::SelfRestriction(slot @ None),
            ) => {
                *slot = Some(property);
                Ok(())
            }
            Some(Kind::Restriction {
                property: slot @ None,
                ..
            }) => {
                *slot = Some(property);
                Ok(())
            }
            Some(Kind::PropertyChain(members)) => {
                members.push(property);
                Ok(())
            }
            _ => Err(Error::Syntax("unexpected object property expression")),
        }
    }

    pub(super) fn push_class(&mut self, value: ClassExpression) -> Result<(), Error> {
        match self.frames.last_mut().map(|f| &mut f.kind) {
            Some(Kind::Classes(_, members) | Kind::BooleanClass(_, members)) => members.push(value),
            Some(Kind::Restriction {
                property: Some(_),
                filler: slot @ None,
                ..
            }) => *slot = Some(Box::new(value)),
            Some(
                Kind::Properties(PropertyAxiom::ClassRelation {
                    class: slot @ None, ..
                })
                | Kind::DataPropertyDomain(Some(_), slot @ None)
                | Kind::ClassAssertion(slot @ None, None)
                | Kind::Key {
                    class: slot @ None, ..
                },
            ) => *slot = Some(Box::new(value)),
            _ => return Err(Error::Syntax("unexpected class expression")),
        }
        Ok(())
    }
    pub(super) fn push_annotation_value(&mut self, value: AnnotationValue) -> Result<(), Error> {
        match self.frames.last_mut().map(|f| &mut f.kind) {
            Some(
                Kind::Annotation {
                    property: Some(_),
                    value: slot @ None,
                }
                | Kind::AnnotationAssertion {
                    subject: Some(_),
                    value: slot @ None,
                    ..
                },
            ) => *slot = Some(Box::new(value)),
            Some(Kind::AnnotationAssertion {
                subject: slot @ None,
                ..
            }) => {
                *slot = Some(Box::new(match value {
                    AnnotationValue::Iri(iri) => AnnotationSubject::Iri(iri),
                    AnnotationValue::AnonymousIndividual(blank) => {
                        AnnotationSubject::AnonymousIndividual(blank)
                    }
                    AnnotationValue::Literal(_) => {
                        return Err(Error::Syntax("invalid annotation subject"));
                    }
                }));
            }
            Some(Kind::AnnotationRelation(
                AnnotationRelation::Domain | AnnotationRelation::Range,
                [Some(_), slot @ None],
            )) => {
                let AnnotationValue::Iri(iri) = value else {
                    return Err(Error::Syntax("annotation domain or range requires an IRI"));
                };
                *slot = Some(iri);
            }
            _ => return Err(Error::Syntax("unexpected annotation value")),
        }
        Ok(())
    }
    pub(crate) fn in_text(&self) -> bool {
        self.in_import()
            || matches!(
                self.frames.last().map(|f| &f.kind),
                Some(Kind::TextValue(..))
            )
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

    /// The error for text that is in no element that has text.
    #[cold]
    pub(crate) fn stray_text(&self, text: &str) -> Error {
        Error::StrayText {
            text: Excerpt::new(text.trim_matches(xml_space)),
            is_before_root: !self.root_found,
        }
    }

    pub(crate) fn append(&mut self, text: &str) -> Result<(), Error> {
        check_text(text)?;
        if let Some(Frame {
            kind: Kind::Import(content) | Kind::TextValue(_, content),
            ..
        }) = self.frames.last_mut()
        {
            if text.len() > self.config.max_event_bytes - content.len() {
                return Err(Error::TextLimit {
                    limit: self.config.max_event_bytes,
                });
            }
            self.terms.text.charge(text.len())?;
            content.push_str(text);
        } else if !text.chars().all(xml_space) {
            return Err(self.stray_text(text));
        }
        Ok(())
    }
}
