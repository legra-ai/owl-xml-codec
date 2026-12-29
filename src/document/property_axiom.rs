//! Object property axioms and their operand slots.

use owl_structural_model::{
    Axiom, AxiomAnnotations, ClassExpression, Individual, ObjectPropertyExpression,
    SubObjectPropertyExpression, UnorderedPair,
};

use super::frame::*;
use crate::Error;

const ASSERTION: &str = "one object property and two individuals";
const CLASS_RELATION: &str = "one object property and one class expression";

type PropertyAxiomBuilder = fn(ObjectPropertyExpression) -> Axiom;

pub(super) enum PropertyAxiom {
    Assertion(
        bool,
        Option<ObjectPropertyExpression>,
        [Option<Box<Individual>>; 2],
    ),
    ClassRelation {
        is_domain: bool,
        property: Option<ObjectPropertyExpression>,
        class: Option<Box<ClassExpression>>,
    },
    Characteristic(PropertyAxiomBuilder, Option<ObjectPropertyExpression>),
    InversePair([Option<ObjectPropertyExpression>; 2]),
    Relation {
        equivalent: bool,
        operands: Vec<ObjectPropertyExpression>,
    },
    Subproperty(
        Option<SubObjectPropertyExpression>,
        Option<ObjectPropertyExpression>,
    ),
}

impl PropertyAxiom {
    pub(super) fn new_frame(tag: &str) -> Option<Kind> {
        let build: PropertyAxiomBuilder = match tag {
            "FunctionalObjectProperty" => Axiom::functional_object_property,
            "InverseFunctionalObjectProperty" => Axiom::inverse_functional_object_property,
            "ReflexiveObjectProperty" => Axiom::reflexive_object_property,
            "IrreflexiveObjectProperty" => Axiom::irreflexive_object_property,
            "SymmetricObjectProperty" => Axiom::symmetric_object_property,
            "AsymmetricObjectProperty" => Axiom::asymmetric_object_property,
            "TransitiveObjectProperty" => Axiom::transitive_object_property,
            "SubObjectPropertyOf" => {
                return Some(Kind::Properties(Self::Subproperty(None, None)));
            }
            "ObjectPropertyDomain" | "ObjectPropertyRange" => {
                return Some(Kind::Properties(Self::ClassRelation {
                    is_domain: tag == "ObjectPropertyDomain",
                    property: None,
                    class: None,
                }));
            }
            "ObjectPropertyAssertion" | "NegativeObjectPropertyAssertion" => {
                return Some(Kind::Properties(Self::Assertion(
                    tag == "NegativeObjectPropertyAssertion",
                    None,
                    [None, None],
                )));
            }
            "InverseObjectProperties" => {
                return Some(Kind::Properties(Self::InversePair([None, None])));
            }
            "EquivalentObjectProperties" | "DisjointObjectProperties" => {
                return Some(Kind::Properties(Self::Relation {
                    equivalent: tag == "EquivalentObjectProperties",
                    operands: Vec::new(),
                }));
            }
            _ => return None,
        };
        Some(Kind::Properties(Self::Characteristic(build, None)))
    }

    /// What it takes, for an error.
    pub(super) const fn parts(&self) -> &'static str {
        match self {
            Self::Assertion(..) => ASSERTION,
            Self::ClassRelation { .. } => CLASS_RELATION,
            Self::Characteristic(..) => "one object property",
            Self::InversePair(_) | Self::Subproperty(..) => "two object properties",
            Self::Relation { .. } => "two or more object properties",
        }
    }

    pub(super) fn accepts_operand(&self) -> bool {
        match self {
            Self::Assertion(_, property, _) => property.is_none(),
            Self::Characteristic(_, slot) => slot.is_none(),
            Self::ClassRelation { property, .. } => property.is_none(),
            Self::InversePair([_, last]) | Self::Subproperty(_, last) => last.is_none(),
            Self::Relation { .. } => true,
        }
    }

    pub(super) fn push(&mut self, property: ObjectPropertyExpression) -> Result<(), Error> {
        match self {
            Self::ClassRelation {
                property: slot @ None,
                ..
            }
            | Self::Assertion(_, slot @ None, [None, None])
            | Self::Characteristic(_, slot @ None)
            | Self::InversePair([slot @ None, _] | [_, slot @ None])
            | Self::Subproperty(Some(_), slot @ None) => {
                *slot = Some(property);
            }
            Self::Subproperty(slot @ None, None) => {
                *slot = Some(SubObjectPropertyExpression::Property(property));
            }
            Self::Relation { operands, .. } => operands.push(property),
            _ => return Err(Error::Syntax("too many object property operands")),
        }
        Ok(())
    }

    pub(super) fn finish(self) -> Result<Axiom, Error> {
        match self {
            Self::ClassRelation {
                is_domain,
                property: Some(property),
                class: Some(class),
            } => {
                let annotations = AxiomAnnotations::empty();
                if is_domain {
                    Ok(Axiom::ObjectPropertyDomain {
                        property,
                        domain: *class,
                        annotations,
                    })
                } else {
                    Ok(Axiom::ObjectPropertyRange {
                        property,
                        range: *class,
                        annotations,
                    })
                }
            }
            Self::ClassRelation { .. } => Err(Error::incomplete(CLASS_RELATION)),
            Self::Assertion(negative, Some(property), [Some(source), Some(target)]) => {
                let build = if negative {
                    Axiom::negative_object_property_assertion
                } else {
                    Axiom::object_property_assertion
                };
                Ok(build(property, *source, *target))
            }
            Self::Assertion(..) => Err(Error::incomplete(ASSERTION)),
            Self::Characteristic(build, Some(property)) => Ok(build(property)),
            Self::Subproperty(Some(sub), Some(sup)) => Ok(Axiom::sub_object_property_of(sub, sup)),
            Self::InversePair([Some(first), Some(second)]) => Ok(Axiom::InverseObjectProperties {
                properties: UnorderedPair::new(first, second),
                annotations: AxiomAnnotations::empty(),
            }),
            Self::Relation {
                equivalent,
                operands,
            } => {
                let found = operands.len();
                let result = if equivalent {
                    Axiom::equivalent_object_properties(operands)
                } else {
                    Axiom::disjoint_object_properties(operands)
                };
                result.map_err(|_| Error::too_few("object properties", 2, found))
            }
            incomplete => Err(Error::incomplete(incomplete.parts())),
        }
    }
}
