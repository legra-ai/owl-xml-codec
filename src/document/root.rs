//! Direct members of the ontology root element.

use iri_rfc3987::Iri;
use owl_structural_model::EntityKind;

use super::attributes::*;
use super::frame::*;
use super::property_axiom::*;
use super::terms::resolve;
use crate::{Error, prefix_table::PrefixTable};

impl Phase {
    /// Classify a direct child of the ontology root and its phase.
    pub(super) fn member(
        local: &str,
        attrs: &mut Attributes<'_>,
        base: &Iri<String>,
    ) -> Result<(Phase, Kind), Error> {
        Ok(match local {
            "Prefix" => {
                let name = PrefixTable::label(attrs.required(AttributeName::Name)?.into_owned())?;
                let iri = resolve(&attrs.required(AttributeName::Iri)?, base)?;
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
                    same: local == "SameIndividual",
                    members: Vec::new(),
                },
            ),
            "DataPropertyAssertion" | "NegativeDataPropertyAssertion" => (
                Phase::Axiom,
                Kind::DataAssertion(local == "NegativeDataPropertyAssertion", None, None, None),
            ),
            "DataPropertyDomain" => (Phase::Axiom, Kind::DataPropertyDomain(None, None)),
            "FunctionalDataProperty" => (Phase::Axiom, Kind::FunctionalDataProperty(None)),
            "DataPropertyRange" | "DatatypeDefinition" => (
                Phase::Axiom,
                Kind::RangeAxiom {
                    head_kind: if local == "DatatypeDefinition" {
                        EntityKind::Datatype
                    } else {
                        EntityKind::DataProperty
                    },
                    head: None,
                    range: None,
                },
            ),
            "SubDataPropertyOf" | "EquivalentDataProperties" | "DisjointDataProperties" => {
                let form = match local {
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
            "SubAnnotationPropertyOf" | "AnnotationPropertyDomain" | "AnnotationPropertyRange" => {
                let form = match local {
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
        })
    }
}
