//! Closing frames: completed constructs become events or parent operands.

use owl_structural_model::{
    Axiom, AxiomAnnotations, ClassExpression, DataRange, EntityKind, FacetRestriction,
    KeyProperties, UnaryDataRange,
};

use super::attributes::xml_space;
use super::data_range_arity::DataRangeArity;
use super::frame::*;
use super::machine::*;
use super::property_axiom::*;
use crate::{Error, OntologyEvent};

/// Syntax error for an n-ary range where OWL 2 requires a unary one.
const UNARY_DATA_RANGE: &str = "a unary data range";

impl Machine {
    /// Complete one popped frame.
    pub(super) fn close(&mut self, kind: Kind, annotations: AxiomAnnotations) -> Result<(), Error> {
        let event = match kind {
            Kind::Root(_) => return Ok(()),
            Kind::Prefix { name, iri } => {
                self.terms.prefixes.declare(name.clone(), iri.clone())?;
                OntologyEvent::Prefix { name, iri }
            }
            Kind::Import(text) => {
                let base = self.bases.current();
                let mut iri = base.resolve(&text)?;
                if let Some(owl_api) = &mut self.terms.owl_api
                    && let Some(other) = owl_api.joined(text.trim_matches(xml_space), base, &iri)?
                {
                    iri = other;
                }
                self.terms.text.charge(iri.as_str().len())?;
                OntologyEvent::Import(iri)
            }
            Kind::Declaration(Some(entity)) => {
                OntologyEvent::Axiom(Box::new(Axiom::declaration(entity)))
            }
            Kind::Declaration(None) => return Err(Error::incomplete("one entity")),
            Kind::Classes(form, operands) => OntologyEvent::Axiom(Box::new(form.finish(operands)?)),
            Kind::Key {
                class,
                objects,
                data,
            } => {
                let class = class
                    .ok_or_else(|| Error::incomplete("one class expression and its properties"))?;
                let properties = KeyProperties::try_new(objects, data)
                    .map_err(|_| Error::too_few("properties", 1, 0))?;
                OntologyEvent::Axiom(Box::new(Axiom::has_key(*class, properties)))
            }
            Kind::NamedClass(iri) => {
                self.push_class(ClassExpression::named(iri))?;
                return Ok(());
            }
            Kind::BooleanClass(operator, operands) => {
                let found = operands.len();
                let class = match operator {
                    BooleanOperator::Intersection => {
                        ClassExpression::object_intersection_of(operands)
                    }
                    BooleanOperator::Union => ClassExpression::object_union_of(operands),
                    BooleanOperator::Complement => {
                        let [operand]: [_; 1] = operands
                            .try_into()
                            .map_err(|_| Error::incomplete("one class expression"))?;
                        Ok(ClassExpression::object_complement_of(operand))
                    }
                }
                .map_err(|_| Error::too_few("class expressions", 2, found))?;
                self.push_class(class)?;
                return Ok(());
            }
            Kind::DataAssertion(negative, Some(property), Some(source), Some(value)) => {
                let annotations = AxiomAnnotations::empty();
                let axiom = if negative {
                    Axiom::NegativeDataPropertyAssertion {
                        property,
                        source: *source,
                        value: *value,
                        annotations,
                    }
                } else {
                    Axiom::DataPropertyAssertion {
                        property,
                        source: *source,
                        value: *value,
                        annotations,
                    }
                };
                OntologyEvent::Axiom(Box::new(axiom))
            }
            Kind::DataAssertion(..) => {
                return Err(Error::incomplete(
                    "one data property, one individual and one Literal",
                ));
            }
            Kind::DataRelation(form, operands) => {
                let found = operands.len();
                let too_few = || Error::too_few("data properties", 2, found);
                let axiom = match form {
                    DataRelationAxiom::Sub => {
                        let [sub, sup]: [_; 2] = operands
                            .try_into()
                            .map_err(|_| Error::incomplete("two data properties"))?;
                        Axiom::sub_data_property_of(sub, sup)
                    }
                    DataRelationAxiom::Equivalent => {
                        Axiom::equivalent_data_properties(operands).map_err(|_| too_few())?
                    }
                    DataRelationAxiom::Disjoint => {
                        Axiom::disjoint_data_properties(operands).map_err(|_| too_few())?
                    }
                };
                OntologyEvent::Axiom(Box::new(axiom))
            }
            Kind::RangeAxiom {
                head_kind,
                head: Some(head),
                range: Some(range),
            } => {
                let axiom = if head_kind == EntityKind::Datatype {
                    Axiom::datatype_definition(head, *range)
                } else {
                    Axiom::data_property_range(
                        head,
                        UnaryDataRange::try_new(*range)
                            .map_err(|_| Error::Syntax(UNARY_DATA_RANGE))?,
                    )
                };
                OntologyEvent::Axiom(Box::new(axiom))
            }
            Kind::RangeAxiom { head_kind, .. } => {
                return Err(Error::incomplete(if head_kind == EntityKind::Datatype {
                    "one datatype and one data range"
                } else {
                    "one data property and one data range"
                }));
            }
            Kind::NamedRange(iri) => {
                self.push_range(DataRange::datatype(iri))?;
                return Ok(());
            }
            Kind::DatatypeRestriction(Some(datatype), facets) => {
                let range = DataRange::datatype_restriction(datatype, facets)
                    .map_err(|_| Error::too_few("FacetRestrictions", 1, 0))?;
                self.push_range(range)?;
                return Ok(());
            }
            Kind::DatatypeRestriction(None, _) => {
                return Err(Error::incomplete("one Datatype and FacetRestrictions"));
            }
            Kind::FacetRestriction(facet, Some(value)) => {
                let Some(Kind::DatatypeRestriction(Some(_), facets)) =
                    self.frames.last_mut().map(|frame| &mut frame.kind)
                else {
                    return Err(Error::Syntax("facet outside datatype restriction"));
                };
                facets.push(FacetRestriction::new(facet, *value));
                return Ok(());
            }
            Kind::FacetRestriction(_, None) => {
                return Err(Error::incomplete("one Literal"));
            }
            Kind::DataRangeRestriction {
                some,
                properties,
                range: Some(range),
            } => {
                let range = range.at_property_count(properties.len())?;
                let expression = if some {
                    ClassExpression::data_some_values_from(properties, range)
                } else {
                    ClassExpression::data_all_values_from(properties, range)
                }
                .map_err(|_| Error::too_few("data properties", 1, 0))?;
                self.push_class(expression)?;
                return Ok(());
            }
            Kind::DataCardinality(form, Some(property), range) => {
                let range = range
                    .map(|range| UnaryDataRange::try_new(*range))
                    .transpose()
                    .map_err(|_| Error::Syntax(UNARY_DATA_RANGE))?;
                let expression = match form {
                    CardinalityRestriction::Min(n) => {
                        ClassExpression::data_min_cardinality(n, property, range)
                    }
                    CardinalityRestriction::Max(n) => {
                        ClassExpression::data_max_cardinality(n, property, range)
                    }
                    CardinalityRestriction::Exact(n) => {
                        ClassExpression::data_exact_cardinality(n, property, range)
                    }
                };
                self.push_class(expression)?;
                return Ok(());
            }
            Kind::DataCardinality(..) => {
                return Err(Error::incomplete("one data property"));
            }
            Kind::DataValueRestriction(Some(property), Some(value)) => {
                self.push_class(ClassExpression::data_has_value(property, *value))?;
                return Ok(());
            }
            Kind::DataRangeRestriction { .. } => {
                return Err(Error::incomplete("data properties and one data range"));
            }
            Kind::DataValueRestriction(..) => {
                return Err(Error::incomplete("one data property and one Literal"));
            }
            Kind::DataEnumeration(literals) => {
                let range = DataRange::data_one_of(literals)
                    .map_err(|_| Error::too_few("Literals", 1, 0))?;
                self.push_range(range)?;
                return Ok(());
            }
            Kind::CompoundRange(operator, operands) => {
                let found = operands.len();
                let range = match operator {
                    BooleanOperator::Intersection => DataRange::data_intersection_of(operands),
                    BooleanOperator::Union => DataRange::data_union_of(operands),
                    BooleanOperator::Complement => {
                        let [operand]: [_; 1] = operands
                            .try_into()
                            .map_err(|_| Error::incomplete("one data range"))?;
                        Ok(DataRange::data_complement_of(operand))
                    }
                }
                .map_err(|_| Error::too_few("data ranges", 2, found))?;
                self.push_range(range)?;
                return Ok(());
            }
            Kind::DataPropertyDomain(Some(property), Some(domain)) => {
                OntologyEvent::Axiom(Box::new(Axiom::data_property_domain(property, *domain)))
            }
            Kind::FunctionalDataProperty(Some(property)) => {
                OntologyEvent::Axiom(Box::new(Axiom::functional_data_property(property)))
            }
            Kind::DataPropertyDomain(..) => {
                return Err(Error::incomplete(
                    "one data property and one class expression",
                ));
            }
            Kind::FunctionalDataProperty(..) => {
                return Err(Error::incomplete("one data property"));
            }
            Kind::ObjectEnumeration(individuals) => {
                let class = ClassExpression::object_one_of(individuals)
                    .map_err(|_| Error::too_few("individuals", 1, 0))?;
                self.push_class(class)?;
                return Ok(());
            }
            Kind::ClassAssertion(Some(class), Some(individual)) => {
                OntologyEvent::Axiom(Box::new(Axiom::class_assertion(*class, *individual)))
            }
            Kind::ClassAssertion(..) => {
                return Err(Error::incomplete("one class expression and one individual"));
            }
            Kind::IndividualRelation { same, members } => {
                let found = members.len();
                let axiom = if same {
                    Axiom::same_individual(members)
                } else {
                    Axiom::different_individuals(members)
                }
                .map_err(|_| Error::too_few("individuals", 2, found))?;
                OntologyEvent::Axiom(Box::new(axiom))
            }
            Kind::Individual(individual) => {
                match self.frames.last_mut().map(|frame| &mut frame.kind) {
                    Some(Kind::ValueRestriction {
                        individual: slot @ None,
                        property: Some(_),
                    })
                    | Some(Kind::ClassAssertion(Some(_), slot @ None))
                    | Some(Kind::Properties(PropertyAxiom::Assertion(
                        _,
                        Some(_),
                        [slot @ None, _] | [_, slot @ None],
                    ))) => {
                        *slot = Some(Box::new(individual));
                    }
                    Some(
                        Kind::IndividualRelation { members, .. } | Kind::ObjectEnumeration(members),
                    ) => members.push(individual),
                    Some(Kind::DataAssertion(_, Some(_), slot @ None, None)) => {
                        *slot = Some(Box::new(individual))
                    }
                    _ => return Err(Error::Syntax("unexpected individual")),
                }
                return Ok(());
            }
            kind => return self.close_remaining(kind, annotations),
        };
        self.emit(event, annotations);
        Ok(())
    }
}
