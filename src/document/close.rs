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
                let iri = base.resolve(&text)?;
                if let Some(owl_api) = &mut self.terms.owl_api {
                    owl_api.joined(text.trim_matches(xml_space), base, &iri);
                }
                self.terms.text.charge(iri.as_str().len())?;
                OntologyEvent::Import(iri)
            }
            Kind::Declaration(Some(entity)) => {
                OntologyEvent::Axiom(Box::new(Axiom::declaration(entity)))
            }
            Kind::Declaration(None) => return Err(Error::Syntax("missing declaration operand")),
            Kind::Classes(form, operands) => OntologyEvent::Axiom(Box::new(form.finish(operands)?)),
            Kind::Key {
                class,
                objects,
                data,
            } => {
                let class = class.ok_or(Error::Syntax("missing HasKey class expression"))?;
                let properties = KeyProperties::try_new(objects, data)
                    .map_err(|_| Error::Syntax("HasKey requires at least one property"))?;
                OntologyEvent::Axiom(Box::new(Axiom::has_key(*class, properties)))
            }
            Kind::NamedClass(iri) => {
                self.push_class(ClassExpression::named(iri))?;
                return Ok(());
            }
            Kind::BooleanClass(operator, operands) => {
                let class = match operator {
                    BooleanOperator::Intersection => {
                        ClassExpression::object_intersection_of(operands)
                    }
                    BooleanOperator::Union => ClassExpression::object_union_of(operands),
                    BooleanOperator::Complement => {
                        let [operand]: [_; 1] = operands.try_into().map_err(|_| {
                            Error::Syntax("ObjectComplementOf requires one operand")
                        })?;
                        Ok(ClassExpression::object_complement_of(operand))
                    }
                }
                .map_err(|_| {
                    Error::Syntax("boolean class expression requires at least two operands")
                })?;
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
                return Err(Error::Syntax("incomplete data property assertion"));
            }
            Kind::DataRelation(form, operands) => {
                let axiom = match form {
                    DataRelationAxiom::Sub => {
                        let [sub, sup]: [_; 2] = operands.try_into().map_err(|_| {
                            Error::Syntax("SubDataPropertyOf requires two operands")
                        })?;
                        Axiom::sub_data_property_of(sub, sup)
                    }
                    DataRelationAxiom::Equivalent => Axiom::equivalent_data_properties(operands)
                        .map_err(|_| {
                            Error::Syntax("EquivalentDataProperties requires at least two operands")
                        })?,
                    DataRelationAxiom::Disjoint => Axiom::disjoint_data_properties(operands)
                        .map_err(|_| {
                            Error::Syntax("DisjointDataProperties requires at least two operands")
                        })?,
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
            Kind::RangeAxiom { .. } => return Err(Error::Syntax("incomplete range axiom")),
            Kind::NamedRange(iri) => {
                self.push_range(DataRange::datatype(iri))?;
                return Ok(());
            }
            Kind::DatatypeRestriction(Some(datatype), facets) => {
                let range = DataRange::datatype_restriction(datatype, facets).map_err(|_| {
                    Error::Syntax("DatatypeRestriction requires at least one facet restriction")
                })?;
                self.push_range(range)?;
                return Ok(());
            }
            Kind::DatatypeRestriction(None, _) => {
                return Err(Error::Syntax("DatatypeRestriction requires a datatype"));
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
                return Err(Error::Syntax("FacetRestriction requires a literal"));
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
                .map_err(|_| Error::Syntax("data restriction requires at least one property"))?;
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
                return Err(Error::Syntax("data cardinality requires a property"));
            }
            Kind::DataValueRestriction(Some(property), Some(value)) => {
                self.push_class(ClassExpression::data_has_value(property, *value))?;
                return Ok(());
            }
            Kind::DataRangeRestriction { .. } | Kind::DataValueRestriction(..) => {
                return Err(Error::Syntax("incomplete data restriction"));
            }
            Kind::DataEnumeration(literals) => {
                let range = DataRange::data_one_of(literals)
                    .map_err(|_| Error::Syntax("DataOneOf requires at least one literal"))?;
                self.push_range(range)?;
                return Ok(());
            }
            Kind::CompoundRange(operator, operands) => {
                let range = match operator {
                    BooleanOperator::Intersection => DataRange::data_intersection_of(operands),
                    BooleanOperator::Union => DataRange::data_union_of(operands),
                    BooleanOperator::Complement => {
                        let [operand]: [_; 1] = operands
                            .try_into()
                            .map_err(|_| Error::Syntax("DataComplementOf requires one operand"))?;
                        Ok(DataRange::data_complement_of(operand))
                    }
                }
                .map_err(|_| Error::Syntax("compound range requires at least two operands"))?;
                self.push_range(range)?;
                return Ok(());
            }
            Kind::DataPropertyDomain(Some(property), Some(domain)) => {
                OntologyEvent::Axiom(Box::new(Axiom::data_property_domain(property, *domain)))
            }
            Kind::FunctionalDataProperty(Some(property)) => {
                OntologyEvent::Axiom(Box::new(Axiom::functional_data_property(property)))
            }
            Kind::DataPropertyDomain(..) | Kind::FunctionalDataProperty(..) => {
                return Err(Error::Syntax("incomplete data property axiom"));
            }
            Kind::ObjectEnumeration(individuals) => {
                let class = ClassExpression::object_one_of(individuals)
                    .map_err(|_| Error::Syntax("ObjectOneOf requires at least one individual"))?;
                self.push_class(class)?;
                return Ok(());
            }
            Kind::ClassAssertion(Some(class), Some(individual)) => {
                OntologyEvent::Axiom(Box::new(Axiom::class_assertion(*class, *individual)))
            }
            Kind::ClassAssertion(..) => {
                return Err(Error::Syntax(
                    "class assertion needs a class and an individual",
                ));
            }
            Kind::IndividualRelation { same, members } => {
                let axiom = if same {
                    Axiom::same_individual(members)
                } else {
                    Axiom::different_individuals(members)
                }
                .map_err(|_| Error::Syntax("at least two individuals"))?;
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
