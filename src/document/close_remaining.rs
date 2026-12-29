//! Closing frames for property, restriction, annotation and entity constructs.

use owl_structural_model::{
    Annotation, AnnotationValue, Axiom, AxiomAnnotations, ClassExpression, ObjectPropertyChain,
    ObjectPropertyExpression, OwlLiteral, SubObjectPropertyExpression,
};

use super::attributes::*;
use super::frame::*;
use super::machine::*;
use super::property_axiom::*;
use crate::{Error, OntologyEvent};

impl Machine {
    /// Complete one popped frame not handled by [`Machine::close`].
    pub(super) fn close_remaining(
        &mut self,
        kind: Kind,
        annotations: AxiomAnnotations,
    ) -> Result<(), Error> {
        let event = match kind {
            Kind::Properties(axiom) => OntologyEvent::Axiom(Box::new(axiom.finish()?)),
            Kind::ValueRestriction {
                property: Some(property),
                individual: Some(individual),
            } => {
                self.push_class(ClassExpression::object_has_value(property, *individual))?;
                return Ok(());
            }
            Kind::SelfRestriction(Some(property)) => {
                self.push_class(ClassExpression::object_has_self(property))?;
                return Ok(());
            }
            Kind::ValueRestriction { .. } | Kind::SelfRestriction(None) => {
                return Err(Error::Syntax(
                    "incomplete has-value or has-self restriction",
                ));
            }
            Kind::Restriction {
                form,
                property: Some(property),
                filler,
            } => {
                let expression = match (form, filler) {
                    (ObjectRestriction::Some, Some(filler)) => {
                        ClassExpression::object_some_values_from(property, *filler)
                    }
                    (ObjectRestriction::All, Some(filler)) => {
                        ClassExpression::object_all_values_from(property, *filler)
                    }
                    (
                        ObjectRestriction::Cardinality(CardinalityRestriction::Min(cardinality)),
                        filler,
                    ) => ClassExpression::object_min_cardinality(
                        cardinality,
                        property,
                        filler.map(|filler| *filler),
                    ),
                    (
                        ObjectRestriction::Cardinality(CardinalityRestriction::Max(cardinality)),
                        filler,
                    ) => ClassExpression::object_max_cardinality(
                        cardinality,
                        property,
                        filler.map(|filler| *filler),
                    ),
                    (
                        ObjectRestriction::Cardinality(CardinalityRestriction::Exact(cardinality)),
                        filler,
                    ) => ClassExpression::object_exact_cardinality(
                        cardinality,
                        property,
                        filler.map(|filler| *filler),
                    ),
                    _ => return Err(Error::Syntax("restriction requires a class filler")),
                };
                self.push_class(expression)?;
                return Ok(());
            }
            Kind::Restriction { .. } => {
                return Err(Error::Syntax("restriction requires property then filler"));
            }
            Kind::Annotation {
                property: Some(property),
                value: Some(value),
            } => {
                let annotation = Annotation::new(property, *value).with_annotations(annotations);
                let parent = self
                    .frames
                    .last_mut()
                    .ok_or(Error::Syntax("annotation outside ontology"))?;
                if matches!(parent.kind, Kind::Root(_)) {
                    self.output = Some(OntologyEvent::OntologyAnnotation(Box::new(annotation)));
                    return Ok(());
                }
                parent.annotations.push(annotation);
                return Ok(());
            }
            Kind::Annotation { .. } => return Err(Error::Syntax("incomplete annotation")),
            Kind::AnnotationAssertion {
                property: Some(property),
                subject: Some(subject),
                value: Some(value),
            } => OntologyEvent::Axiom(Box::new(Axiom::annotation_assertion(
                property, *subject, *value,
            ))),
            Kind::AnnotationRelation(form, [Some(first), Some(second)]) => {
                let axiom = match form {
                    AnnotationRelation::Sub => Axiom::sub_annotation_property_of(first, second),
                    AnnotationRelation::Domain => Axiom::annotation_property_domain(first, second),
                    AnnotationRelation::Range => Axiom::annotation_property_range(first, second),
                };
                OntologyEvent::Axiom(Box::new(axiom))
            }
            Kind::AnnotationAssertion { .. } | Kind::AnnotationRelation(..) => {
                return Err(Error::Syntax("incomplete annotation axiom"));
            }
            Kind::AnnotationProperty(property) => {
                match self.frames.last_mut().map(|f| &mut f.kind) {
                    Some(
                        Kind::Annotation {
                            property: slot @ None,
                            ..
                        }
                        | Kind::AnnotationAssertion {
                            property: slot @ None,
                            ..
                        }
                        | Kind::AnnotationRelation(_, [slot @ None, None])
                        | Kind::AnnotationRelation(AnnotationRelation::Sub, [Some(_), slot @ None]),
                    ) => *slot = Some(property),
                    _ => return Err(Error::Syntax("unexpected annotation property")),
                }
                return Ok(());
            }
            Kind::TextValue(kind, text) => {
                let value = match kind {
                    TextKind::Iri => {
                        AnnotationValue::Iri(self.terms.resolve(&text, self.bases.current())?)
                    }
                    TextKind::AbbreviatedIri => {
                        let name = text.trim_matches(xml_space);
                        AnnotationValue::Iri(self.terms.expand(name, self.bases.current())?)
                    }
                    TextKind::Literal { datatype, language } => {
                        let literal = match (datatype, language) {
                            (Some(datatype), None) => OwlLiteral::typed(text, datatype)
                                .map_err(|_| Error::Syntax("invalid typed literal metadata"))?,
                            (None, Some(language)) => OwlLiteral::language_tagged(
                                text,
                                rdf_structural_model::LanguageTag::try_new(language)
                                    .map_err(|_| Error::Syntax("invalid language tag"))?,
                            ),
                            (None, None) => OwlLiteral::string(text),
                            _ => return Err(Error::Syntax("literal metadata conflict")),
                        };
                        AnnotationValue::Literal(literal)
                    }
                };
                match self.frames.last_mut().map(|frame| &mut frame.kind) {
                    Some(
                        Kind::DataAssertion(_, Some(_), Some(_), slot @ None)
                        | Kind::FacetRestriction(_, slot @ None)
                        | Kind::DataValueRestriction(Some(_), slot @ None),
                    ) => {
                        let AnnotationValue::Literal(literal) = value else {
                            return Err(Error::Syntax("expected literal operand"));
                        };
                        *slot = Some(Box::new(literal));
                    }
                    Some(Kind::DataEnumeration(literals)) => {
                        let AnnotationValue::Literal(literal) = value else {
                            return Err(Error::Syntax("expected DataOneOf literal"));
                        };
                        literals.push(literal);
                    }
                    _ => self.push_annotation_value(value)?,
                }
                return Ok(());
            }
            Kind::AnnotationValue(value) => {
                self.push_annotation_value(value)?;
                return Ok(());
            }
            Kind::PropertyChain(members) => {
                let chain = ObjectPropertyChain::try_new(members)
                    .map_err(|_| Error::Syntax("at least two object property chain members"))?;
                let Some(Kind::Properties(PropertyAxiom::Subproperty(slot @ None, None))) =
                    self.frames.last_mut().map(|frame| &mut frame.kind)
                else {
                    return Err(Error::Syntax(
                        "object property chain outside subproperty operand",
                    ));
                };
                *slot = Some(SubObjectPropertyExpression::Chain(chain));
                return Ok(());
            }
            Kind::InverseProperty(Some(iri)) => {
                self.push_property(ObjectPropertyExpression::inverse_of(iri))?;
                return Ok(());
            }
            Kind::InverseProperty(None) => {
                return Err(Error::Syntax("missing named property in ObjectInverseOf"));
            }
            Kind::NamedProperty(iri) => {
                if let Some(Kind::InverseProperty(slot @ None)) =
                    self.frames.last_mut().map(|frame| &mut frame.kind)
                {
                    *slot = Some(iri);
                } else {
                    self.push_property(ObjectPropertyExpression::named(iri))?;
                }
                return Ok(());
            }
            Kind::Entity(entity) => {
                match self.frames.last_mut().map(|frame| &mut frame.kind) {
                    Some(Kind::Declaration(slot)) => *slot = Some(entity),
                    Some(Kind::RangeAxiom {
                        head: slot @ None, ..
                    }) => *slot = Some(entity.iri().clone()),
                    Some(Kind::DatatypeRestriction(slot @ None, _)) => {
                        *slot = Some(entity.iri().clone());
                    }
                    Some(
                        Kind::DataValueRestriction(slot @ None, None)
                        | Kind::DataCardinality(_, slot @ None, None),
                    ) => *slot = Some(entity.iri().clone()),
                    Some(Kind::DataRangeRestriction {
                        properties,
                        range: None,
                        ..
                    }) => properties.push(entity.iri().clone()),
                    Some(Kind::Key { data, .. }) => data.push(entity.iri().clone()),
                    Some(Kind::DataRelation(_, operands)) => {
                        operands.push(entity.iri().clone());
                    }
                    Some(Kind::DataAssertion(_, slot @ None, None, None)) => {
                        *slot = Some(entity.iri().clone())
                    }
                    Some(
                        Kind::DataPropertyDomain(slot @ None, None)
                        | Kind::FunctionalDataProperty(slot @ None),
                    ) => *slot = Some(entity.iri().clone()),
                    _ => return Err(Error::Syntax("entity outside axiom")),
                }
                return Ok(());
            }
            _ => unreachable!("Machine::close handles every other frame kind"),
        };
        self.emit(event, annotations);
        Ok(())
    }
}
