//! Classification of child elements beneath an open frame.

use iri_rfc3987::Iri;
use owl_structural_model::{Entity, EntityKind};

use super::attributes::*;
use super::frame::*;
use super::operands::*;
use super::property_axiom::*;
use crate::{Config, Error, prefix_table::PrefixTable};

impl Kind {
    /// Classify a child element of this frame, without the frame stack.
    pub(super) fn child(
        &mut self,
        local: &str,
        attrs: &mut Attributes,
        base: &Iri<String>,
        prefixes: &PrefixTable,
        config: &Config,
    ) -> Result<Kind, Error> {
        let complement_full = matches!(self, Kind::CompoundRange(BooleanOperator::Complement, operands) if !operands.is_empty());
        Ok(match self {
            Kind::Declaration(slot) if slot.is_none() => {
                let kind = match local {
                    "Class" => EntityKind::Class,
                    "ObjectProperty" => EntityKind::ObjectProperty,
                    "DataProperty" => EntityKind::DataProperty,
                    "AnnotationProperty" => EntityKind::AnnotationProperty,
                    "NamedIndividual" => EntityKind::NamedIndividual,
                    "Datatype" => EntityKind::Datatype,
                    _ => return Err(Error::Unsupported("declaration operand")),
                };
                let iri = entity_iri(attrs, base, prefixes)?;
                Kind::Entity(Entity::new(kind, iri))
            }
            Kind::IndividualRelation { members, .. } => {
                if members.len() == 1024 {
                    return Err(Error::IndividualOperandLimit { limit: 1024 });
                }
                individual_frame(
                    local,
                    attrs,
                    base,
                    prefixes,
                    config.blank_node_scope.as_ref(),
                )?
            }
            Kind::DataAssertion(_, None, None, None) if local == "DataProperty" => Kind::Entity(
                Entity::new(EntityKind::DataProperty, entity_iri(attrs, base, prefixes)?),
            ),
            Kind::DataAssertion(_, Some(_), None, None) => individual_frame(
                local,
                attrs,
                base,
                prefixes,
                config.blank_node_scope.as_ref(),
            )?,
            Kind::DataAssertion(_, Some(_), Some(_), None) if local == "Literal" => {
                literal_frame(attrs, base)?
            }
            Kind::DataAssertion(..) => {
                return Err(Error::Syntax(
                    "expected data property, individual, and literal",
                ));
            }
            Kind::DataRelation(form, operands) => {
                if local != "DataProperty" {
                    return Err(Error::Syntax("expected data property operand"));
                }
                if matches!(form, DataRelationAxiom::Sub) && operands.len() == 2 {
                    return Err(Error::Syntax("SubDataPropertyOf requires two operands"));
                }
                Kind::Entity(Entity::new(
                    EntityKind::DataProperty,
                    entity_iri(attrs, base, prefixes)?,
                ))
            }
            Kind::RangeAxiom {
                head_kind,
                head: None,
                ..
            } => {
                if !matches!(
                    (*head_kind, local),
                    (EntityKind::DataProperty, "DataProperty") | (EntityKind::Datatype, "Datatype")
                ) {
                    return Err(Error::Syntax("invalid head operand for range axiom"));
                }
                Kind::Entity(Entity::new(*head_kind, entity_iri(attrs, base, prefixes)?))
            }
            Kind::RangeAxiom { range: None, .. } | Kind::CompoundRange(..) => {
                if complement_full {
                    return Err(Error::Syntax("DataComplementOf requires one operand"));
                }
                data_range_frame(local, attrs, base, prefixes)?
            }
            Kind::DataRangeRestriction { range: None, .. } if local == "DataProperty" => {
                Kind::Entity(Entity::new(
                    EntityKind::DataProperty,
                    entity_iri(attrs, base, prefixes)?,
                ))
            }
            Kind::DataRangeRestriction {
                properties,
                range: None,
                ..
            } if !properties.is_empty() => data_range_frame(local, attrs, base, prefixes)?,
            Kind::DataRangeRestriction { .. } => {
                return Err(Error::Syntax(
                    "expected data properties followed by one data range",
                ));
            }
            Kind::DataCardinality(_, None, None) if local == "DataProperty" => Kind::Entity(
                Entity::new(EntityKind::DataProperty, entity_iri(attrs, base, prefixes)?),
            ),
            Kind::DataCardinality(_, Some(_), None) => {
                data_range_frame(local, attrs, base, prefixes)?
            }
            Kind::DataCardinality(..) => {
                return Err(Error::Syntax("expected data property and optional range"));
            }
            Kind::DataValueRestriction(None, None) if local == "DataProperty" => Kind::Entity(
                Entity::new(EntityKind::DataProperty, entity_iri(attrs, base, prefixes)?),
            ),
            Kind::DataValueRestriction(Some(_), None) if local == "Literal" => {
                literal_frame(attrs, base)?
            }
            Kind::DataValueRestriction(..) => {
                return Err(Error::Syntax(
                    "expected data property followed by one literal",
                ));
            }
            Kind::DatatypeRestriction(None, _) if local == "Datatype" => Kind::Entity(Entity::new(
                EntityKind::Datatype,
                entity_iri(attrs, base, prefixes)?,
            )),
            Kind::DatatypeRestriction(Some(_), _) if local == "FacetRestriction" => {
                Kind::FacetRestriction(resolve(&attrs.required("facet")?, base)?, None)
            }
            Kind::DatatypeRestriction(..) => {
                return Err(Error::Syntax(
                    "expected datatype followed by facet restrictions",
                ));
            }
            Kind::FacetRestriction(_, None) if local == "Literal" => literal_frame(attrs, base)?,
            Kind::FacetRestriction(..) => {
                return Err(Error::Syntax("expected one facet literal"));
            }
            Kind::DataEnumeration(_) if local == "Literal" => literal_frame(attrs, base)?,
            Kind::DataEnumeration(_) => {
                return Err(Error::Syntax("expected DataOneOf literal"));
            }
            Kind::RangeAxiom { .. } => {
                return Err(Error::Syntax("excess range axiom operand"));
            }
            Kind::DataPropertyDomain(None, None) | Kind::FunctionalDataProperty(None)
                if local == "DataProperty" =>
            {
                Kind::Entity(Entity::new(
                    EntityKind::DataProperty,
                    entity_iri(attrs, base, prefixes)?,
                ))
            }
            Kind::DataPropertyDomain(Some(_), None) | Kind::ClassAssertion(None, None) => {
                if matches!(
                    local,
                    "NamedIndividual"
                        | "AnonymousIndividual"
                        | "ObjectProperty"
                        | "DataProperty"
                        | "Datatype"
                        | "Literal"
                ) {
                    return Err(Error::Syntax("expected class expression"));
                }
                class_expression(local, attrs, base, prefixes)?
            }
            Kind::DataPropertyDomain(..) | Kind::FunctionalDataProperty(..) => {
                return Err(Error::Syntax("invalid data property axiom operand"));
            }
            Kind::ObjectEnumeration(_)
            | Kind::ClassAssertion(Some(_), None)
            | Kind::Properties(PropertyAxiom::Assertion(_, Some(_), [_, None]))
            | Kind::ValueRestriction {
                property: Some(_),
                individual: None,
            } => individual_frame(
                local,
                attrs,
                base,
                prefixes,
                config.blank_node_scope.as_ref(),
            )?,
            Kind::Key { class: None, .. } => match local {
                "ObjectProperty" | "ObjectInverseOf" | "DataProperty" => {
                    return Err(Error::Syntax("HasKey starts with a class expression"));
                }
                tag => class_expression(tag, attrs, base, prefixes)?,
            },
            Kind::Key { data, .. } => match local {
                "DataProperty" => Kind::Entity(Entity::new(
                    EntityKind::DataProperty,
                    entity_iri(attrs, base, prefixes)?,
                )),
                tag if data.is_empty() => property_expression(tag, attrs, base, prefixes)?,
                _ => return Err(Error::Syntax("expected HasKey data property")),
            },
            Kind::Classes(form, operands) => {
                form.check_operand_limit(operands.len(), config.max_class_operands)?;
                class_expression(local, attrs, base, prefixes)?
            }
            Kind::BooleanClass(operator, operands) => {
                if matches!(operator, BooleanOperator::Complement) && !operands.is_empty() {
                    return Err(Error::Syntax("ObjectComplementOf requires one operand"));
                }
                class_expression(local, attrs, base, prefixes)?
            }
            Kind::Properties(PropertyAxiom::ClassRelation {
                property: Some(_),
                class: None,
                ..
            }) => class_expression(local, attrs, base, prefixes)?,
            Kind::ValueRestriction { property: None, .. } | Kind::SelfRestriction(None) => {
                property_expression(local, attrs, base, prefixes)?
            }
            Kind::ValueRestriction { .. } | Kind::SelfRestriction(_) => {
                return Err(Error::Syntax("invalid has-value or has-self operands"));
            }
            Kind::Restriction { property: None, .. } => {
                property_expression(local, attrs, base, prefixes)?
            }
            Kind::Restriction { filler: None, .. } => {
                class_expression(local, attrs, base, prefixes)?
            }
            Kind::Restriction { .. } => {
                return Err(Error::Syntax("too many restriction operands"));
            }
            Kind::Annotation { property: None, .. }
            | Kind::AnnotationAssertion { property: None, .. }
            | Kind::AnnotationRelation(_, [None, None])
            | Kind::AnnotationRelation(AnnotationRelation::Sub, [Some(_), None])
                if local == "AnnotationProperty" =>
            {
                Kind::AnnotationProperty(entity_iri(attrs, base, prefixes)?)
            }
            Kind::AnnotationRelation(
                AnnotationRelation::Domain | AnnotationRelation::Range,
                [Some(_), None],
            ) if matches!(local, "IRI" | "AbbreviatedIRI") => {
                annotation_value_frame(local, attrs, base, None)?
            }
            Kind::AnnotationAssertion {
                property: Some(_),
                subject: None,
                ..
            } if local != "Literal" => {
                annotation_value_frame(local, attrs, base, config.blank_node_scope.as_ref())?
            }
            Kind::Annotation {
                property: Some(_),
                value: None,
            }
            | Kind::AnnotationAssertion {
                property: Some(_),
                subject: Some(_),
                value: None,
            } => annotation_value_frame(local, attrs, base, config.blank_node_scope.as_ref())?,
            Kind::Annotation { .. }
            | Kind::AnnotationAssertion { .. }
            | Kind::AnnotationRelation(..) => {
                return Err(Error::Syntax("invalid annotation operand"));
            }
            Kind::Properties(axiom) => {
                let tag = local;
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
                    _ => property_expression(tag, attrs, base, prefixes)?,
                }
            }
            Kind::PropertyChain(members) => {
                let limit = config.max_property_chain;
                if members.len() == limit {
                    return Err(Error::PropertyChainLimit { limit });
                }
                property_expression(local, attrs, base, prefixes)?
            }
            Kind::InverseProperty(None) if local == "ObjectProperty" => {
                Kind::NamedProperty(entity_iri(attrs, base, prefixes)?)
            }
            Kind::InverseProperty(_) => {
                return Err(Error::Syntax("ObjectInverseOf expects one named property"));
            }
            Kind::Declaration(_) => {
                return Err(Error::Syntax("too many axiom operands"));
            }
            _ => return Err(Error::Syntax("unexpected nested element")),
        })
    }
}
