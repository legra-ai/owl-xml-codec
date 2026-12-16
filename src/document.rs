use std::collections::BTreeMap;

use iri_rfc3987::{Iri, IriRef};
use owl_structural_model::{
    Annotation, AnnotationSubject, AnnotationValue, Axiom, AxiomAnnotations, BlankNodeId,
    Cardinality, ClassExpression, DataRange, Entity, EntityKind, FacetRestriction, Individual,
    KeyProperties, ObjectPropertyChain, ObjectPropertyExpression, OntologyId, OwlLiteral,
    SubObjectPropertyExpression, UnorderedPair,
};
use quick_xml::XmlVersion;
use quick_xml::events::BytesStart;
use quick_xml::name::{Namespace, NamespaceResolver, PrefixDeclaration, ResolveResult};

use crate::{Config, Error, OntologyEvent, local_entities::LocalEntities};

pub(super) const OWL: &str = "http://www.w3.org/2002/07/owl#";
const XML: &str = "http://www.w3.org/XML/1998/namespace";
const XSI: &str = "http://www.w3.org/2001/XMLSchema-instance";

struct Frame {
    base: Iri<String>,
    kind: Kind,
    annotations: Vec<Annotation>,
    operands_started: bool,
}

enum Kind {
    Root(Phase),
    Prefix {
        name: String,
        iri: Iri<String>,
    },
    Import(String),
    Declaration(Option<Entity>),
    Classes(ClassAxiom, Vec<ClassExpression>),
    Key {
        class: Option<ClassExpression>,
        objects: Vec<ObjectPropertyExpression>,
        data: Vec<Iri<String>>,
    },
    NamedClass(Iri<String>),
    BooleanClass(BooleanOperator, Vec<ClassExpression>),
    Restriction {
        form: ObjectRestriction,
        property: Option<ObjectPropertyExpression>,
        filler: Option<ClassExpression>,
    },
    Annotation {
        property: Option<Iri<String>>,
        value: Option<AnnotationValue>,
    },
    AnnotationAssertion {
        property: Option<Iri<String>>,
        subject: Option<AnnotationSubject>,
        value: Option<AnnotationValue>,
    },
    AnnotationRelation(AnnotationRelation, [Option<Iri<String>>; 2]),
    ValueRestriction {
        property: Option<ObjectPropertyExpression>,
        individual: Option<Individual>,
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
        Option<Individual>,
        Option<Box<OwlLiteral>>,
    ),
    DataPropertyDomain(Option<Iri<String>>, Option<ClassExpression>),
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
    ClassAssertion(Option<ClassExpression>, Option<Individual>),
    ObjectEnumeration(Vec<Individual>),
    Properties(PropertyAxiom),
    PropertyChain(Vec<ObjectPropertyExpression>),
    InverseProperty(Option<Iri<String>>),
    NamedProperty(Iri<String>),
    Entity(Entity),
}

enum ObjectRestriction {
    Some,
    All,
    Cardinality(CardinalityRestriction),
}

enum CardinalityRestriction {
    Min(Cardinality),
    Max(Cardinality),
    Exact(Cardinality),
}

enum BooleanOperator {
    Intersection,
    Union,
    Complement,
}

enum AnnotationRelation {
    Sub,
    Domain,
    Range,
}

enum DataRelationAxiom {
    Sub,
    Equivalent,
    Disjoint,
}

enum TextKind {
    Iri,
    AbbreviatedIri,
    Literal {
        datatype: Option<Iri<String>>,
        language: Option<String>,
    },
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

    fn finish(self, operands: Vec<ClassExpression>) -> Result<Axiom, Error> {
        if self == Self::SubClassOf {
            let [sub, sup]: [ClassExpression; 2] = operands
                .try_into()
                .map_err(|_| Error::Syntax("SubClassOf requires two class operands"))?;
            return Ok(Axiom::sub_class_of(sub, sup));
        }
        let mut operands = operands.into_iter();
        let head = if self == Self::DisjointUnion {
            Some(
                match operands
                    .next()
                    .ok_or(Error::Syntax("missing DisjointUnion class"))?
                {
                    ClassExpression::Named(v) => v,
                    _ => return Err(Error::Syntax("DisjointUnion starts with a named class")),
                },
            )
        } else {
            None
        };
        let classes = operands.collect();
        match head {
            Some(class) => Axiom::disjoint_union(class, classes),
            None if self == Self::EquivalentClasses => Axiom::equivalent_classes(classes),
            None => Axiom::disjoint_classes(classes),
        }
        .map_err(|_| Error::Syntax("at least two class list operands"))
    }

    fn check_operand_limit(self, count: usize, limit: usize) -> Result<(), Error> {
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
    Annotation,
    Axiom,
}

pub(crate) struct Machine {
    pub(crate) config: Config,
    pub(crate) root_found: bool,
    // bounded: one frame per open element, capped by the nesting depth limit;
    // frames hold the one axiom under construction, capped by the axiom node limit.
    frames: Vec<Frame>,
    // bounded: capped by the configured prefix declaration limit.
    prefixes: BTreeMap<String, Iri<String>>,
    axiom_nodes: usize,
}

impl Machine {
    pub(crate) fn new(config: Config) -> Self {
        Self {
            config,
            root_found: false,
            frames: Vec::new(),
            prefixes: BTreeMap::new(),
            axiom_nodes: 0,
        }
    }

    pub(crate) fn start(
        &mut self,
        resolver: &mut NamespaceResolver,
        element: &BytesStart<'_>,
        entities: Option<&LocalEntities>,
    ) -> Result<Option<OntologyEvent>, Error> {
        if self.frames.len() >= self.config.max_depth {
            return Err(Error::StructureLimit("nesting depth"));
        }
        let mut attrs =
            Attributes::parse(resolver, element, entities, self.config.max_event_bytes)?;
        let (namespace, local) = resolver.resolve_element(element.name());
        if !matches!(namespace, ResolveResult::Bound(value) if value.0 == OWL) {
            return Err(Error::Syntax("expected an OWL namespace element"));
        }
        let inherited = self.frames.last().map_or(&self.config.base, |f| &f.base);
        let base = match attrs.remove("xml:base") {
            Some(reference) => resolve(&reference, inherited)?,
            None => inherited.clone(),
        };
        if self.frames.len() == 1 {
            self.axiom_nodes = 0;
        }
        self.axiom_nodes = self
            .axiom_nodes
            .checked_add(1)
            .ok_or(Error::StructureLimit("axiom nodes"))?;
        if self.axiom_nodes > self.config.max_axiom_nodes {
            return Err(Error::StructureLimit("axiom nodes"));
        }
        let mut output = None;
        let annotation = local.as_ref() == "Annotation";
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
                return Err(Error::Syntax("annotations must precede operands"));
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
                            prefix_name(&name)?;
                            let iri = resolve(&attrs.required("IRI")?, &base)?;
                            (Phase::Prefix, Kind::Prefix { name, iri })
                        }
                        "Import" => (Phase::Import, Kind::Import(String::new())),
                        "Annotation" => (
                            Phase::Annotation,
                            Kind::Annotation {
                                property: None,
                                value: None,
                            },
                        ),
                        "Declaration" => (Phase::Axiom, Kind::Declaration(None)),
                        "SameIndividual" | "DifferentIndividuals" => (
                            Phase::Axiom,
                            Kind::IndividualRelation {
                                same: local.as_ref() == "SameIndividual",
                                members: Vec::new(),
                            },
                        ),
                        "DataPropertyAssertion" | "NegativeDataPropertyAssertion" => (
                            Phase::Axiom,
                            Kind::DataAssertion(
                                local.as_ref() == "NegativeDataPropertyAssertion",
                                None,
                                None,
                                None,
                            ),
                        ),
                        "DataPropertyDomain" => {
                            (Phase::Axiom, Kind::DataPropertyDomain(None, None))
                        }
                        "FunctionalDataProperty" => {
                            (Phase::Axiom, Kind::FunctionalDataProperty(None))
                        }
                        "DataPropertyRange" | "DatatypeDefinition" => (
                            Phase::Axiom,
                            Kind::RangeAxiom {
                                head_kind: if local.as_ref() == "DatatypeDefinition" {
                                    EntityKind::Datatype
                                } else {
                                    EntityKind::DataProperty
                                },
                                head: None,
                                range: None,
                            },
                        ),
                        "SubDataPropertyOf"
                        | "EquivalentDataProperties"
                        | "DisjointDataProperties" => {
                            let form = match local.as_ref() {
                                "SubDataPropertyOf" => DataRelationAxiom::Sub,
                                "EquivalentDataProperties" => DataRelationAxiom::Equivalent,
                                _ => DataRelationAxiom::Disjoint,
                            };
                            (Phase::Axiom, Kind::DataRelation(form, Vec::new()))
                        }
                        "AnnotationAssertion" => (
                            Phase::Axiom,
                            Kind::AnnotationAssertion {
                                property: None,
                                subject: None,
                                value: None,
                            },
                        ),
                        "SubAnnotationPropertyOf"
                        | "AnnotationPropertyDomain"
                        | "AnnotationPropertyRange" => {
                            let form = match local.as_ref() {
                                "SubAnnotationPropertyOf" => AnnotationRelation::Sub,
                                "AnnotationPropertyDomain" => AnnotationRelation::Domain,
                                _ => AnnotationRelation::Range,
                            };
                            (Phase::Axiom, Kind::AnnotationRelation(form, [None, None]))
                        }
                        "HasKey" => (
                            Phase::Axiom,
                            Kind::Key {
                                class: None,
                                objects: Vec::new(),
                                data: Vec::new(),
                            },
                        ),
                        "ClassAssertion" => (Phase::Axiom, Kind::ClassAssertion(None, None)),
                        member => (
                            Phase::Axiom,
                            ClassAxiom::new_frame(member)
                                .or_else(|| PropertyAxiom::new_frame(member))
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
                Some(Kind::IndividualRelation { members, .. }) => {
                    if members.len() == 1024 {
                        return Err(Error::IndividualOperandLimit { limit: 1024 });
                    }
                    individual_frame(
                        local.as_ref(),
                        &mut attrs,
                        &base,
                        &self.prefixes,
                        self.config.blank_node_scope.as_ref(),
                    )?
                }
                Some(Kind::DataAssertion(_, None, None, None))
                    if local.as_ref() == "DataProperty" =>
                {
                    Kind::Entity(Entity::new(
                        EntityKind::DataProperty,
                        entity_iri(&mut attrs, &base, &self.prefixes)?,
                    ))
                }
                Some(Kind::DataAssertion(_, Some(_), None, None)) => individual_frame(
                    local.as_ref(),
                    &mut attrs,
                    &base,
                    &self.prefixes,
                    self.config.blank_node_scope.as_ref(),
                )?,
                Some(Kind::DataAssertion(_, Some(_), Some(_), None))
                    if local.as_ref() == "Literal" =>
                {
                    literal_frame(&mut attrs, &base)?
                }
                Some(Kind::DataAssertion(..)) => {
                    return Err(Error::Syntax(
                        "expected data property, individual, and literal",
                    ));
                }
                Some(Kind::DataRelation(form, operands)) => {
                    if local.as_ref() != "DataProperty" {
                        return Err(Error::Syntax("expected data property operand"));
                    }
                    if matches!(form, DataRelationAxiom::Sub) && operands.len() == 2 {
                        return Err(Error::Syntax("SubDataPropertyOf requires two operands"));
                    }
                    Kind::Entity(Entity::new(
                        EntityKind::DataProperty,
                        entity_iri(&mut attrs, &base, &self.prefixes)?,
                    ))
                }
                Some(Kind::RangeAxiom {
                    head_kind,
                    head: None,
                    ..
                }) => {
                    if !matches!(
                        (*head_kind, local.as_ref()),
                        (EntityKind::DataProperty, "DataProperty")
                            | (EntityKind::Datatype, "Datatype")
                    ) {
                        return Err(Error::Syntax("invalid head operand for range axiom"));
                    }
                    Kind::Entity(Entity::new(
                        *head_kind,
                        entity_iri(&mut attrs, &base, &self.prefixes)?,
                    ))
                }
                Some(Kind::RangeAxiom { range: None, .. } | Kind::CompoundRange(..)) => {
                    if matches!(self.frames.last().map(|frame| &frame.kind),
                        Some(Kind::CompoundRange(BooleanOperator::Complement, operands)) if !operands.is_empty())
                    {
                        return Err(Error::Syntax("DataComplementOf requires one operand"));
                    }
                    data_range_frame(local.as_ref(), &mut attrs, &base, &self.prefixes)?
                }
                Some(Kind::DataRangeRestriction { range: None, .. })
                    if local.as_ref() == "DataProperty" =>
                {
                    Kind::Entity(Entity::new(
                        EntityKind::DataProperty,
                        entity_iri(&mut attrs, &base, &self.prefixes)?,
                    ))
                }
                Some(Kind::DataRangeRestriction {
                    properties,
                    range: None,
                    ..
                }) if !properties.is_empty() => {
                    data_range_frame(local.as_ref(), &mut attrs, &base, &self.prefixes)?
                }
                Some(Kind::DataRangeRestriction { .. }) => {
                    return Err(Error::Syntax(
                        "expected data properties followed by one data range",
                    ));
                }
                Some(Kind::DataCardinality(_, None, None)) if local.as_ref() == "DataProperty" => {
                    Kind::Entity(Entity::new(
                        EntityKind::DataProperty,
                        entity_iri(&mut attrs, &base, &self.prefixes)?,
                    ))
                }
                Some(Kind::DataCardinality(_, Some(_), None)) => {
                    data_range_frame(local.as_ref(), &mut attrs, &base, &self.prefixes)?
                }
                Some(Kind::DataCardinality(..)) => {
                    return Err(Error::Syntax("expected data property and optional range"));
                }
                Some(Kind::DataValueRestriction(None, None))
                    if local.as_ref() == "DataProperty" =>
                {
                    Kind::Entity(Entity::new(
                        EntityKind::DataProperty,
                        entity_iri(&mut attrs, &base, &self.prefixes)?,
                    ))
                }
                Some(Kind::DataValueRestriction(Some(_), None)) if local.as_ref() == "Literal" => {
                    literal_frame(&mut attrs, &base)?
                }
                Some(Kind::DataValueRestriction(..)) => {
                    return Err(Error::Syntax(
                        "expected data property followed by one literal",
                    ));
                }
                Some(Kind::DatatypeRestriction(None, _)) if local.as_ref() == "Datatype" => {
                    Kind::Entity(Entity::new(
                        EntityKind::Datatype,
                        entity_iri(&mut attrs, &base, &self.prefixes)?,
                    ))
                }
                Some(Kind::DatatypeRestriction(Some(_), _))
                    if local.as_ref() == "FacetRestriction" =>
                {
                    Kind::FacetRestriction(resolve(&attrs.required("facet")?, &base)?, None)
                }
                Some(Kind::DatatypeRestriction(..)) => {
                    return Err(Error::Syntax(
                        "expected datatype followed by facet restrictions",
                    ));
                }
                Some(Kind::FacetRestriction(_, None)) if local.as_ref() == "Literal" => {
                    literal_frame(&mut attrs, &base)?
                }
                Some(Kind::FacetRestriction(..)) => {
                    return Err(Error::Syntax("expected one facet literal"));
                }
                Some(Kind::DataEnumeration(_)) if local.as_ref() == "Literal" => {
                    literal_frame(&mut attrs, &base)?
                }
                Some(Kind::DataEnumeration(_)) => {
                    return Err(Error::Syntax("expected DataOneOf literal"));
                }
                Some(Kind::RangeAxiom { .. }) => {
                    return Err(Error::Syntax("excess range axiom operand"));
                }
                Some(Kind::DataPropertyDomain(None, None) | Kind::FunctionalDataProperty(None))
                    if local.as_ref() == "DataProperty" =>
                {
                    Kind::Entity(Entity::new(
                        EntityKind::DataProperty,
                        entity_iri(&mut attrs, &base, &self.prefixes)?,
                    ))
                }
                Some(
                    Kind::DataPropertyDomain(Some(_), None) | Kind::ClassAssertion(None, None),
                ) => {
                    if matches!(
                        local.as_ref(),
                        "NamedIndividual"
                            | "AnonymousIndividual"
                            | "ObjectProperty"
                            | "DataProperty"
                            | "Datatype"
                            | "Literal"
                    ) {
                        return Err(Error::Syntax("expected class expression"));
                    }
                    class_expression(local.as_ref(), &mut attrs, &base, &self.prefixes)?
                }
                Some(Kind::DataPropertyDomain(..) | Kind::FunctionalDataProperty(..)) => {
                    return Err(Error::Syntax("invalid data property axiom operand"));
                }
                Some(
                    Kind::ObjectEnumeration(_)
                    | Kind::ClassAssertion(Some(_), None)
                    | Kind::Properties(PropertyAxiom::Assertion(_, Some(_), [_, None]))
                    | Kind::ValueRestriction {
                        property: Some(_),
                        individual: None,
                    },
                ) => individual_frame(
                    local.as_ref(),
                    &mut attrs,
                    &base,
                    &self.prefixes,
                    self.config.blank_node_scope.as_ref(),
                )?,
                Some(Kind::Key { class: None, .. }) => match local.as_ref() {
                    "ObjectProperty" | "ObjectInverseOf" | "DataProperty" => {
                        return Err(Error::Syntax("HasKey starts with a class expression"));
                    }
                    tag => class_expression(tag, &mut attrs, &base, &self.prefixes)?,
                },
                Some(Kind::Key { data, .. }) => match local.as_ref() {
                    "DataProperty" => Kind::Entity(Entity::new(
                        EntityKind::DataProperty,
                        entity_iri(&mut attrs, &base, &self.prefixes)?,
                    )),
                    tag if data.is_empty() => {
                        property_expression(tag, &mut attrs, &base, &self.prefixes)?
                    }
                    _ => return Err(Error::Syntax("expected HasKey data property")),
                },
                Some(Kind::Classes(form, operands)) => {
                    form.check_operand_limit(operands.len(), self.config.max_class_operands)?;
                    class_expression(local.as_ref(), &mut attrs, &base, &self.prefixes)?
                }
                Some(Kind::BooleanClass(operator, operands)) => {
                    if matches!(operator, BooleanOperator::Complement) && !operands.is_empty() {
                        return Err(Error::Syntax("ObjectComplementOf requires one operand"));
                    }
                    class_expression(local.as_ref(), &mut attrs, &base, &self.prefixes)?
                }
                Some(Kind::Properties(PropertyAxiom::ClassRelation {
                    property: Some(_),
                    class: None,
                    ..
                })) => class_expression(local.as_ref(), &mut attrs, &base, &self.prefixes)?,
                Some(Kind::ValueRestriction { property: None, .. })
                | Some(Kind::SelfRestriction(None)) => {
                    property_expression(local.as_ref(), &mut attrs, &base, &self.prefixes)?
                }
                Some(Kind::ValueRestriction { .. } | Kind::SelfRestriction(_)) => {
                    return Err(Error::Syntax("invalid has-value or has-self operands"));
                }
                Some(Kind::Restriction { property: None, .. }) => {
                    property_expression(local.as_ref(), &mut attrs, &base, &self.prefixes)?
                }
                Some(Kind::Restriction { filler: None, .. }) => {
                    class_expression(local.as_ref(), &mut attrs, &base, &self.prefixes)?
                }
                Some(Kind::Restriction { .. }) => {
                    return Err(Error::Syntax("too many restriction operands"));
                }
                Some(
                    Kind::Annotation { property: None, .. }
                    | Kind::AnnotationAssertion { property: None, .. }
                    | Kind::AnnotationRelation(_, [None, None])
                    | Kind::AnnotationRelation(AnnotationRelation::Sub, [Some(_), None]),
                ) if local.as_ref() == "AnnotationProperty" => {
                    Kind::AnnotationProperty(entity_iri(&mut attrs, &base, &self.prefixes)?)
                }
                Some(Kind::AnnotationRelation(
                    AnnotationRelation::Domain | AnnotationRelation::Range,
                    [Some(_), None],
                )) if matches!(local.as_ref(), "IRI" | "AbbreviatedIRI") => {
                    annotation_value_frame(local.as_ref(), &mut attrs, &base, None)?
                }
                Some(Kind::AnnotationAssertion {
                    property: Some(_),
                    subject: None,
                    ..
                }) if local.as_ref() != "Literal" => annotation_value_frame(
                    local.as_ref(),
                    &mut attrs,
                    &base,
                    self.config.blank_node_scope.as_ref(),
                )?,
                Some(
                    Kind::Annotation {
                        property: Some(_),
                        value: None,
                    }
                    | Kind::AnnotationAssertion {
                        property: Some(_),
                        subject: Some(_),
                        value: None,
                    },
                ) => annotation_value_frame(
                    local.as_ref(),
                    &mut attrs,
                    &base,
                    self.config.blank_node_scope.as_ref(),
                )?,
                Some(
                    Kind::Annotation { .. }
                    | Kind::AnnotationAssertion { .. }
                    | Kind::AnnotationRelation(..),
                ) => {
                    return Err(Error::Syntax("invalid annotation operand"));
                }
                Some(Kind::Properties(axiom)) => {
                    let tag = local.as_ref();
                    if tag == "Annotation" {
                        return Err(Error::Unsupported("axiom annotation"));
                    }
                    if !axiom.accepts_operand() {
                        return Err(Error::Syntax("too many object property operands"));
                    }
                    match tag {
                        "ObjectPropertyChain"
                            if matches!(axiom, PropertyAxiom::Subproperty(None, None)) =>
                        {
                            Kind::PropertyChain(Vec::new())
                        }
                        _ => property_expression(tag, &mut attrs, &base, &self.prefixes)?,
                    }
                }
                Some(Kind::PropertyChain(members)) => {
                    let limit = self.config.max_property_chain;
                    if members.len() == limit {
                        return Err(Error::PropertyChainLimit { limit });
                    }
                    property_expression(local.as_ref(), &mut attrs, &base, &self.prefixes)?
                }
                Some(Kind::InverseProperty(None)) if local.as_ref() == "ObjectProperty" => {
                    Kind::NamedProperty(entity_iri(&mut attrs, &base, &self.prefixes)?)
                }
                Some(Kind::InverseProperty(_)) => {
                    return Err(Error::Syntax("ObjectInverseOf expects one named property"));
                }
                Some(Kind::Declaration(_)) => {
                    return Err(Error::Syntax("too many axiom operands"));
                }
                Some(_) => return Err(Error::Syntax("unexpected nested element")),
            }
        };
        attrs.exhausted()?;
        self.frames.push(Frame {
            base,
            kind,
            annotations: Vec::new(),
            operands_started: false,
        });
        Ok(output)
    }

    pub(crate) fn end(&mut self) -> Result<Option<OntologyEvent>, Error> {
        let frame = self
            .frames
            .pop()
            .ok_or(Error::Syntax("unmatched end element"))?;
        let annotations = AxiomAnnotations::new(frame.annotations);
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
            Kind::Key {
                class,
                objects,
                data,
            } => {
                let class = class.ok_or(Error::Syntax("missing HasKey class expression"))?;
                let properties = KeyProperties::try_new(objects, data)
                    .map_err(|_| Error::Syntax("HasKey requires at least one property"))?;
                OntologyEvent::Axiom(Box::new(Axiom::has_key(class, properties)))
            }
            Kind::NamedClass(iri) => {
                self.push_class(ClassExpression::named(iri))?;
                return Ok(None);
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
                return Ok(None);
            }
            Kind::DataAssertion(negative, Some(property), Some(source), Some(value)) => {
                let annotations = AxiomAnnotations::empty();
                let axiom = if negative {
                    Axiom::NegativeDataPropertyAssertion {
                        property,
                        source,
                        value: *value,
                        annotations,
                    }
                } else {
                    Axiom::DataPropertyAssertion {
                        property,
                        source,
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
                    Axiom::data_property_range(head, *range)
                };
                OntologyEvent::Axiom(Box::new(axiom))
            }
            Kind::RangeAxiom { .. } => return Err(Error::Syntax("incomplete range axiom")),
            Kind::NamedRange(iri) => {
                self.push_range(DataRange::datatype(iri))?;
                return Ok(None);
            }
            Kind::DatatypeRestriction(Some(datatype), facets) => {
                let range = DataRange::datatype_restriction(datatype, facets).map_err(|_| {
                    Error::Syntax("DatatypeRestriction requires at least one facet restriction")
                })?;
                self.push_range(range)?;
                return Ok(None);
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
                return Ok(None);
            }
            Kind::FacetRestriction(_, None) => {
                return Err(Error::Syntax("FacetRestriction requires a literal"));
            }
            Kind::DataRangeRestriction {
                some,
                properties,
                range: Some(range),
            } => {
                let expression = if some {
                    ClassExpression::data_some_values_from(properties, *range)
                } else {
                    ClassExpression::data_all_values_from(properties, *range)
                }
                .map_err(|_| Error::Syntax("data restriction requires at least one property"))?;
                self.push_class(expression)?;
                return Ok(None);
            }
            Kind::DataCardinality(form, Some(property), range) => {
                let range = range.map(|range| *range);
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
                return Ok(None);
            }
            Kind::DataCardinality(..) => {
                return Err(Error::Syntax("data cardinality requires a property"));
            }
            Kind::DataValueRestriction(Some(property), Some(value)) => {
                self.push_class(ClassExpression::data_has_value(property, *value))?;
                return Ok(None);
            }
            Kind::DataRangeRestriction { .. } | Kind::DataValueRestriction(..) => {
                return Err(Error::Syntax("incomplete data restriction"));
            }
            Kind::DataEnumeration(literals) => {
                let range = DataRange::data_one_of(literals)
                    .map_err(|_| Error::Syntax("DataOneOf requires at least one literal"))?;
                self.push_range(range)?;
                return Ok(None);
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
                return Ok(None);
            }
            Kind::DataPropertyDomain(Some(property), Some(domain)) => {
                OntologyEvent::Axiom(Box::new(Axiom::data_property_domain(property, domain)))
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
                return Ok(None);
            }
            Kind::ClassAssertion(Some(class), Some(individual)) => {
                OntologyEvent::Axiom(Box::new(Axiom::class_assertion(class, individual)))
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
                        *slot = Some(individual);
                    }
                    Some(
                        Kind::IndividualRelation { members, .. } | Kind::ObjectEnumeration(members),
                    ) => members.push(individual),
                    Some(Kind::DataAssertion(_, Some(_), slot @ None, None)) => {
                        *slot = Some(individual)
                    }
                    _ => return Err(Error::Syntax("unexpected individual")),
                }
                return Ok(None);
            }
            Kind::Properties(axiom) => OntologyEvent::Axiom(Box::new(axiom.finish()?)),
            Kind::ValueRestriction {
                property: Some(property),
                individual: Some(individual),
            } => {
                self.push_class(ClassExpression::object_has_value(property, individual))?;
                return Ok(None);
            }
            Kind::SelfRestriction(Some(property)) => {
                self.push_class(ClassExpression::object_has_self(property))?;
                return Ok(None);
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
                        ClassExpression::object_some_values_from(property, filler)
                    }
                    (ObjectRestriction::All, Some(filler)) => {
                        ClassExpression::object_all_values_from(property, filler)
                    }
                    (
                        ObjectRestriction::Cardinality(CardinalityRestriction::Min(cardinality)),
                        filler,
                    ) => ClassExpression::object_min_cardinality(cardinality, property, filler),
                    (
                        ObjectRestriction::Cardinality(CardinalityRestriction::Max(cardinality)),
                        filler,
                    ) => ClassExpression::object_max_cardinality(cardinality, property, filler),
                    (
                        ObjectRestriction::Cardinality(CardinalityRestriction::Exact(cardinality)),
                        filler,
                    ) => ClassExpression::object_exact_cardinality(cardinality, property, filler),
                    _ => return Err(Error::Syntax("restriction requires a class filler")),
                };
                self.push_class(expression)?;
                return Ok(None);
            }
            Kind::Restriction { .. } => {
                return Err(Error::Syntax("restriction requires property then filler"));
            }
            Kind::Annotation {
                property: Some(property),
                value: Some(value),
            } => {
                let annotation = Annotation::new(property, value).with_annotations(annotations);
                let parent = self
                    .frames
                    .last_mut()
                    .ok_or(Error::Syntax("annotation outside ontology"))?;
                if matches!(parent.kind, Kind::Root(_)) {
                    return Ok(Some(OntologyEvent::OntologyAnnotation(Box::new(
                        annotation,
                    ))));
                }
                parent.annotations.push(annotation);
                return Ok(None);
            }
            Kind::Annotation { .. } => return Err(Error::Syntax("incomplete annotation")),
            Kind::AnnotationAssertion {
                property: Some(property),
                subject: Some(subject),
                value: Some(value),
            } => OntologyEvent::Axiom(Box::new(Axiom::annotation_assertion(
                property, subject, value,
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
                return Ok(None);
            }
            Kind::TextValue(kind, text) => {
                let value = match kind {
                    TextKind::Iri => AnnotationValue::Iri(resolve(&text, &frame.base)?),
                    TextKind::AbbreviatedIri => {
                        let mut attrs = Attributes::default();
                        attrs.0.insert(
                            "abbreviatedIRI".to_owned(),
                            text.trim_matches(xml_space).to_owned(),
                        );
                        AnnotationValue::Iri(entity_iri(&mut attrs, &frame.base, &self.prefixes)?)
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
                return Ok(None);
            }
            Kind::AnnotationValue(value) => {
                self.push_annotation_value(value)?;
                return Ok(None);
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
                return Ok(None);
            }
            Kind::InverseProperty(Some(iri)) => {
                self.push_property(ObjectPropertyExpression::inverse_of(iri))?;
                return Ok(None);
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
                return Ok(None);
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
                return Ok(None);
            }
        };
        Ok(Some(match event {
            OntologyEvent::Axiom(axiom) => {
                OntologyEvent::Axiom(Box::new(axiom.with_annotations(annotations)))
            }
            other => other,
        }))
    }

    fn push_range(&mut self, range: DataRange) -> Result<(), Error> {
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

    fn push_property(&mut self, property: ObjectPropertyExpression) -> Result<(), Error> {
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

    fn push_class(&mut self, value: ClassExpression) -> Result<(), Error> {
        match self.frames.last_mut().map(|f| &mut f.kind) {
            Some(Kind::Classes(_, members) | Kind::BooleanClass(_, members)) => members.push(value),
            Some(Kind::Restriction {
                property: Some(_),
                filler: slot @ None,
                ..
            }) => *slot = Some(value),
            Some(
                Kind::Properties(PropertyAxiom::ClassRelation {
                    class: slot @ None, ..
                })
                | Kind::DataPropertyDomain(Some(_), slot @ None)
                | Kind::ClassAssertion(slot @ None, None)
                | Kind::Key {
                    class: slot @ None, ..
                },
            ) => *slot = Some(value),
            _ => return Err(Error::Syntax("unexpected class expression")),
        }
        Ok(())
    }
    fn push_annotation_value(&mut self, value: AnnotationValue) -> Result<(), Error> {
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
            ) => *slot = Some(value),
            Some(Kind::AnnotationAssertion {
                subject: slot @ None,
                ..
            }) => {
                *slot = Some(match value {
                    AnnotationValue::Iri(iri) => AnnotationSubject::Iri(iri),
                    AnnotationValue::AnonymousIndividual(blank) => {
                        AnnotationSubject::AnonymousIndividual(blank)
                    }
                    AnnotationValue::Literal(_) => {
                        return Err(Error::Syntax("invalid annotation subject"));
                    }
                });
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

    pub(crate) fn append(&mut self, text: &str) -> Result<(), Error> {
        check_text(text)?;
        if let Some(Frame {
            kind: Kind::Import(content) | Kind::TextValue(_, content),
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

enum PropertyAxiom {
    Assertion(
        bool,
        Option<ObjectPropertyExpression>,
        [Option<Individual>; 2],
    ),
    ClassRelation {
        is_domain: bool,
        property: Option<ObjectPropertyExpression>,
        class: Option<ClassExpression>,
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
    fn new_frame(tag: &str) -> Option<Kind> {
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

    fn accepts_operand(&self) -> bool {
        match self {
            Self::Assertion(_, property, _) => property.is_none(),
            Self::Characteristic(_, slot) => slot.is_none(),
            Self::ClassRelation { property, .. } => property.is_none(),
            Self::InversePair([_, last]) | Self::Subproperty(_, last) => last.is_none(),
            Self::Relation { .. } => true,
        }
    }

    fn push(&mut self, property: ObjectPropertyExpression) -> Result<(), Error> {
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

    fn finish(self) -> Result<Axiom, Error> {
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
                        domain: class,
                        annotations,
                    })
                } else {
                    Ok(Axiom::ObjectPropertyRange {
                        property,
                        range: class,
                        annotations,
                    })
                }
            }
            Self::ClassRelation { .. } => Err(Error::Syntax("expected a property and a class")),
            Self::Assertion(negative, Some(property), [Some(source), Some(target)]) => {
                let build = if negative {
                    Axiom::negative_object_property_assertion
                } else {
                    Axiom::object_property_assertion
                };
                Ok(build(property, source, target))
            }
            Self::Assertion(..) => Err(Error::Syntax(
                "object property assertion needs a property and two individuals",
            )),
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
                let result = if equivalent {
                    Axiom::equivalent_object_properties(operands)
                } else {
                    Axiom::disjoint_object_properties(operands)
                };
                result.map_err(|_| {
                    Error::Syntax("object property relation requires at least two operands")
                })
            }
            _ => Err(Error::Syntax("missing object property operand")),
        }
    }
}

fn class_expression(
    tag: &str,
    attrs: &mut Attributes,
    base: &Iri<String>,
    prefixes: &BTreeMap<String, Iri<String>>,
) -> Result<Kind, Error> {
    match tag {
        "Class" => Ok(Kind::NamedClass(entity_iri(attrs, base, prefixes)?)),
        "ObjectIntersectionOf" => Ok(Kind::BooleanClass(
            BooleanOperator::Intersection,
            Vec::new(),
        )),
        "ObjectUnionOf" => Ok(Kind::BooleanClass(BooleanOperator::Union, Vec::new())),
        "ObjectComplementOf" => Ok(Kind::BooleanClass(BooleanOperator::Complement, Vec::new())),
        "ObjectHasValue" => Ok(Kind::ValueRestriction {
            property: None,
            individual: None,
        }),
        "DataHasValue" => Ok(Kind::DataValueRestriction(None, None)),
        "DataSomeValuesFrom" | "DataAllValuesFrom" => Ok(Kind::DataRangeRestriction {
            some: tag == "DataSomeValuesFrom",
            properties: Vec::new(),
            range: None,
        }),
        "ObjectHasSelf" => Ok(Kind::SelfRestriction(None)),
        "ObjectOneOf" => Ok(Kind::ObjectEnumeration(Vec::new())),
        "ObjectSomeValuesFrom" | "ObjectAllValuesFrom" => Ok(Kind::Restriction {
            form: if tag == "ObjectSomeValuesFrom" {
                ObjectRestriction::Some
            } else {
                ObjectRestriction::All
            },
            property: None,
            filler: None,
        }),
        "ObjectMinCardinality"
        | "ObjectMaxCardinality"
        | "ObjectExactCardinality"
        | "DataMinCardinality"
        | "DataMaxCardinality"
        | "DataExactCardinality" => {
            let raw = attrs.required("cardinality")?;
            let cardinality = cardinality_attribute(&raw)?;
            let form = match tag {
                "ObjectMinCardinality" | "DataMinCardinality" => {
                    CardinalityRestriction::Min(cardinality)
                }
                "ObjectMaxCardinality" | "DataMaxCardinality" => {
                    CardinalityRestriction::Max(cardinality)
                }
                _ => CardinalityRestriction::Exact(cardinality),
            };
            if tag.starts_with("Data") {
                Ok(Kind::DataCardinality(form, None, None))
            } else {
                Ok(Kind::Restriction {
                    form: ObjectRestriction::Cardinality(form),
                    property: None,
                    filler: None,
                })
            }
        }
        _ => Err(Error::Unsupported("class expression")),
    }
}

fn cardinality_attribute(raw: &str) -> Result<Cardinality, Error> {
    // XML Schema whitespace collapse permits surrounding XML whitespace.
    // Internal whitespace is still outside the integer lexical grammar.
    let value = raw.trim_matches(xml_space);
    let digits = value.strip_prefix(['+', '-']).unwrap_or(value);
    let cardinality = Cardinality::try_new(digits)
        .map_err(|_| Error::Syntax("invalid nonnegative cardinality"))?;
    if value.starts_with('-') && cardinality.as_str() != "0" {
        return Err(Error::Syntax("invalid nonnegative cardinality"));
    }
    Ok(cardinality)
}

fn data_range_frame(
    tag: &str,
    attrs: &mut Attributes,
    base: &Iri<String>,
    prefixes: &BTreeMap<String, Iri<String>>,
) -> Result<Kind, Error> {
    match tag {
        "Datatype" => Ok(Kind::NamedRange(entity_iri(attrs, base, prefixes)?)),
        "DataIntersectionOf" => Ok(Kind::CompoundRange(
            BooleanOperator::Intersection,
            Vec::new(),
        )),
        "DataUnionOf" => Ok(Kind::CompoundRange(BooleanOperator::Union, Vec::new())),
        "DataComplementOf" => Ok(Kind::CompoundRange(BooleanOperator::Complement, Vec::new())),
        "DataOneOf" => Ok(Kind::DataEnumeration(Vec::new())),
        "DatatypeRestriction" => Ok(Kind::DatatypeRestriction(None, Vec::new())),
        _ => Err(Error::Syntax("expected data range operand")),
    }
}

fn individual_frame(
    tag: &str,
    attrs: &mut Attributes,
    base: &Iri<String>,
    prefixes: &BTreeMap<String, Iri<String>>,
    scope: Option<&Iri<String>>,
) -> Result<Kind, Error> {
    let individual = match tag {
        "NamedIndividual" => Individual::Named(entity_iri(attrs, base, prefixes)?),
        "AnonymousIndividual" => Individual::Anonymous(scoped_blank(attrs, scope)?),
        _ => return Err(Error::Syntax("expected individual")),
    };
    Ok(Kind::Individual(individual))
}

fn scoped_blank(attrs: &mut Attributes, scope: Option<&Iri<String>>) -> Result<BlankNodeId, Error> {
    let scope = scope.ok_or(Error::Unsupported(
        "anonymous individual requires caller scope",
    ))?;
    let label = attrs.required("nodeID")?;
    if !nc_name(&label) {
        return Err(Error::Syntax("nodeID must be an XML NCName"));
    }
    BlankNodeId::try_new(scope.clone(), label)
        .map_err(|_| Error::Syntax("invalid anonymous nodeID"))
}

fn annotation_value_frame(
    tag: &str,
    attrs: &mut Attributes,
    base: &Iri<String>,
    blank_node_scope: Option<&Iri<String>>,
) -> Result<Kind, Error> {
    match tag {
        "IRI" => Ok(Kind::TextValue(TextKind::Iri, String::new())),
        "AbbreviatedIRI" => Ok(Kind::TextValue(TextKind::AbbreviatedIri, String::new())),
        "Literal" => literal_frame(attrs, base),
        "AnonymousIndividual" => Ok(Kind::AnnotationValue(AnnotationValue::AnonymousIndividual(
            scoped_blank(attrs, blank_node_scope)?,
        ))),
        _ => Err(Error::Syntax("annotation value required")),
    }
}

fn property_expression(
    tag: &str,
    attrs: &mut Attributes,
    base: &Iri<String>,
    prefixes: &BTreeMap<String, Iri<String>>,
) -> Result<Kind, Error> {
    match tag {
        "ObjectInverseOf" => Ok(Kind::InverseProperty(None)),
        "ObjectProperty" => entity_iri(attrs, base, prefixes).map(Kind::NamedProperty),
        _ => Err(Error::Syntax("expected object property expression")),
    }
}

#[derive(Default)]
struct Attributes(BTreeMap<String, String>);

impl Attributes {
    fn parse(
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
                    && (!nc_name(name) || value.is_empty())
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

    fn remove(&mut self, key: &str) -> Option<String> {
        self.0.remove(key)
    }

    fn required(&mut self, key: &str) -> Result<String, Error> {
        self.remove(key)
            .ok_or(Error::Syntax("missing required attribute"))
    }

    fn exhausted(self) -> Result<(), Error> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(Error::Unsupported("attribute"))
        }
    }
}

fn literal_frame(attrs: &mut Attributes, base: &Iri<String>) -> Result<Kind, Error> {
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

fn entity_iri(
    attrs: &mut Attributes,
    base: &Iri<String>,
    prefixes: &BTreeMap<String, Iri<String>>,
) -> Result<Iri<String>, Error> {
    match (attrs.remove("IRI"), attrs.remove("abbreviatedIRI")) {
        (Some(reference), None) => resolve(&reference, base),
        (None, Some(curie)) => {
            let (prefix, suffix) = curie
                .split_once(':')
                .ok_or(Error::Syntax("expected prefix separator"))?;
            let namespace = prefixes
                .get(prefix)
                .ok_or(Error::Syntax("undeclared prefix"))?;
            abbreviated_local(suffix)?;
            Iri::parse_owned(format!("{namespace}{suffix}"))
                .map_err(|_| Error::Syntax("invalid expanded IRI"))
        }
        _ => Err(Error::Syntax(
            "exactly one of IRI or abbreviatedIRI is required",
        )),
    }
}

pub(super) fn prefix_name(name: &str) -> Result<(), Error> {
    let mut chars = name.chars();
    if let Some(first) = chars.next()
        && (!nc_name_start(first)
            || first == '_'
            || !chars.all(nc_name_char)
            || name.ends_with('.'))
    {
        return Err(Error::Syntax("invalid prefix name"));
    }
    Ok(())
}

fn abbreviated_local(name: &str) -> Result<(), Error> {
    let mut chars = name.chars();
    if let Some(first) = chars.next()
        && (!(nc_name_start(first) || first.is_ascii_digit())
            || !chars.all(nc_name_char)
            || name.ends_with('.'))
    {
        return Err(Error::Syntax("invalid abbreviated IRI local part"));
    }
    Ok(())
}

fn resolve(value: &str, base: &Iri<String>) -> Result<Iri<String>, Error> {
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

// XML 1.0 Fifth Edition NameStartChar/NameChar, excluding the namespace colon.
// The OWL/XML PN character productions use the same ranges but different
// start and end constraints for prefix names and local parts.
fn nc_name_start(c: char) -> bool {
    matches!(c, 'A'..='Z' | '_' | 'a'..='z' | '\u{c0}'..='\u{d6}' | '\u{d8}'..='\u{f6}' | '\u{f8}'..='\u{2ff}' | '\u{370}'..='\u{37d}' | '\u{37f}'..='\u{1fff}' | '\u{200c}'..='\u{200d}' | '\u{2070}'..='\u{218f}' | '\u{2c00}'..='\u{2fef}' | '\u{3001}'..='\u{d7ff}' | '\u{f900}'..='\u{fdcf}' | '\u{fdf0}'..='\u{fffd}' | '\u{10000}'..='\u{effff}')
}

fn nc_name_char(c: char) -> bool {
    nc_name_start(c)
        || matches!(c, '-' | '.' | '0'..='9' | '\u{b7}' | '\u{300}'..='\u{36f}' | '\u{203f}'..='\u{2040}')
}

pub(super) fn nc_name(value: &str) -> bool {
    let mut chars = value.chars();
    chars.next().is_some_and(nc_name_start) && chars.all(nc_name_char)
}
