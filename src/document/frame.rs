//! Element frames: the kind of OWL/XML construct each open element builds.

use iri_namespace::PrefixLabel;
use iri_rfc3987::Iri;
use owl_structural_model::{
    Annotation, AnnotationSubject, AnnotationValue, Axiom, Cardinality, ClassExpression, DataRange,
    Entity, EntityKind, FacetRestriction, Individual, ObjectPropertyExpression, OwlLiteral,
};

use super::literal_form::LiteralForm;
use super::property_axiom::*;
use crate::Error;

pub(crate) const OWL: &str = "http://www.w3.org/2002/07/owl#";
pub(super) const XML: &str = "http://www.w3.org/XML/1998/namespace";
pub(super) const XSI: &str = "http://www.w3.org/2001/XMLSchema-instance";

pub(super) struct Frame {
    pub(super) kind: Kind,
    pub(super) annotations: Vec<Annotation>,
    pub(super) operands_started: bool,
    /// Whether the element opened a namespace scope.
    pub(super) scoped: bool,
}

pub(super) enum Kind {
    Root(Phase),
    Prefix {
        name: PrefixLabel<String>,
        iri: Iri<String>,
    },
    Import(String),
    Declaration(Option<Entity>),
    Classes(ClassAxiom, Vec<ClassExpression>),
    Key {
        class: Option<Box<ClassExpression>>,
        objects: Vec<ObjectPropertyExpression>,
        data: Vec<Iri<String>>,
    },
    NamedClass(Iri<String>),
    BooleanClass(BooleanOperator, Vec<ClassExpression>),
    Restriction {
        form: ObjectRestriction,
        property: Option<ObjectPropertyExpression>,
        filler: Option<Box<ClassExpression>>,
    },
    Annotation {
        property: Option<Iri<String>>,
        value: Option<Box<AnnotationValue>>,
    },
    AnnotationAssertion {
        property: Option<Iri<String>>,
        subject: Option<Box<AnnotationSubject>>,
        value: Option<Box<AnnotationValue>>,
    },
    AnnotationRelation(AnnotationRelation, [Option<Iri<String>>; 2]),
    ValueRestriction {
        property: Option<ObjectPropertyExpression>,
        individual: Option<Box<Individual>>,
    },
    SelfRestriction(Option<ObjectPropertyExpression>),
    DataValueRestriction(Option<Iri<String>>, Option<Box<OwlLiteral>>),
    DataCardinality(
        CardinalityRestriction,
        Option<Iri<String>>,
        Option<Box<DataRange>>,
    ),
    DataRangeRestriction {
        some: bool,
        properties: Vec<Iri<String>>,
        range: Option<Box<DataRange>>,
    },
    Individual(Individual),
    DataAssertion(
        bool,
        Option<Iri<String>>,
        Option<Box<Individual>>,
        Option<Box<OwlLiteral>>,
    ),
    DataPropertyDomain(Option<Iri<String>>, Option<Box<ClassExpression>>),
    FunctionalDataProperty(Option<Iri<String>>),
    DataRelation(DataRelationAxiom, Vec<Iri<String>>),
    RangeAxiom {
        head_kind: EntityKind,
        head: Option<Iri<String>>,
        range: Option<Box<DataRange>>,
    },
    NamedRange(Iri<String>),
    CompoundRange(BooleanOperator, Vec<DataRange>),
    DataEnumeration(Vec<OwlLiteral>),
    DatatypeRestriction(Option<Iri<String>>, Vec<FacetRestriction>),
    FacetRestriction(Iri<String>, Option<Box<OwlLiteral>>),
    IndividualRelation {
        same: bool,
        members: Vec<Individual>,
    },
    AnnotationProperty(Iri<String>),
    AnnotationValue(AnnotationValue),
    TextValue(TextKind, String),
    ClassAssertion(Option<Box<ClassExpression>>, Option<Box<Individual>>),
    ObjectEnumeration(Vec<Individual>),
    Properties(PropertyAxiom),
    PropertyChain(Vec<ObjectPropertyExpression>),
    InverseProperty(Option<Iri<String>>),
    NamedProperty(Iri<String>),
    Entity(Entity),
}

pub(super) enum ObjectRestriction {
    Some,
    All,
    Cardinality(CardinalityRestriction),
}

pub(super) enum CardinalityRestriction {
    Min(Cardinality),
    Max(Cardinality),
    Exact(Cardinality),
}

pub(super) enum BooleanOperator {
    Intersection,
    Union,
    Complement,
}

pub(super) enum AnnotationRelation {
    Sub,
    Domain,
    Range,
}

impl AnnotationRelation {
    /// What it takes, for an error.
    pub(super) const fn parts(&self) -> &'static str {
        match self {
            Self::Sub => "two annotation properties",
            Self::Domain | Self::Range => "one annotation property and one IRI",
        }
    }
}

pub(super) enum DataRelationAxiom {
    Sub,
    Equivalent,
    Disjoint,
}

pub(super) enum TextKind {
    Iri,
    AbbreviatedIri,
    Literal(LiteralForm),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ClassAxiom {
    SubClassOf,
    EquivalentClasses,
    DisjointClasses,
    DisjointUnion,
}

impl ClassAxiom {
    pub(super) fn new_frame(name: &str) -> Option<Kind> {
        let form = match name {
            "SubClassOf" => Self::SubClassOf,
            "EquivalentClasses" => Self::EquivalentClasses,
            "DisjointClasses" => Self::DisjointClasses,
            "DisjointUnion" => Self::DisjointUnion,
            _ => return None,
        };
        Some(Kind::Classes(form, Vec::new()))
    }

    pub(super) fn finish(self, operands: Vec<ClassExpression>) -> Result<Axiom, Error> {
        if self == Self::SubClassOf {
            let [sub, sup]: [ClassExpression; 2] = operands
                .try_into()
                .map_err(|_| Error::incomplete("two class expressions"))?;
            return Ok(Axiom::sub_class_of(sub, sup));
        }
        let mut operands = operands.into_iter();
        let head = if self == Self::DisjointUnion {
            Some(
                match operands
                    .next()
                    .ok_or_else(|| Error::incomplete("one Class and class expressions"))?
                {
                    ClassExpression::Named(v) => v,
                    _ => return Err(Error::incomplete("a Class as its first part")),
                },
            )
        } else {
            None
        };
        // bounded: by the operand limit.
        let classes: Vec<_> = operands.collect();
        let found = classes.len();
        match head {
            Some(class) => Axiom::disjoint_union(class, classes),
            None if self == Self::EquivalentClasses => Axiom::equivalent_classes(classes),
            None => Axiom::disjoint_classes(classes),
        }
        .map_err(|_| Error::too_few("class expressions", 2, found))
    }

    pub(super) fn check_operand_limit(self, count: usize, limit: usize) -> Result<(), Error> {
        if self == Self::SubClassOf {
            if count == 2 {
                return Err(Error::surplus("two class expressions"));
            }
        } else if count.saturating_sub(usize::from(self == Self::DisjointUnion)) == limit {
            return Err(Error::ClassOperandLimit { limit });
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Phase {
    Prefix,
    Import,
    Annotation,
    Axiom,
}
