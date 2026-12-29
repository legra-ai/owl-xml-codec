//! Operand element classification shared by frames.

use iri_rfc3987::Iri;
use owl_structural_model::{AnnotationValue, BlankNodeId, Cardinality, Individual};

use super::attributes::*;
use super::bases::Base;
use super::frame::*;
use super::terms::Terms;
use crate::{ElementProblem, Error, Excerpt, prefix_table::NcName};

pub(super) fn class_expression(
    tag: &str,
    attrs: &mut Attributes<'_>,
    base: &Base,
    terms: &mut Terms,
) -> Result<Kind, Error> {
    match tag {
        "Class" => Ok(Kind::NamedClass(terms.entity_iri(attrs, base)?)),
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
            let raw = attrs.required(AttributeName::Cardinality)?;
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
        other => Err(Error::unsupported_element(other, "a class expression")),
    }
}

fn cardinality_attribute(raw: &str) -> Result<Cardinality, Error> {
    // XML Schema whitespace collapse permits surrounding XML whitespace.
    // Internal whitespace is still outside the integer lexical grammar.
    let value = raw.trim_matches(xml_space);
    let invalid = || ElementProblem::Cardinality(Excerpt::new(value));
    let digits = value.strip_prefix(['+', '-']).unwrap_or(value);
    let cardinality = Cardinality::try_new(digits).map_err(|_| invalid())?;
    if value.starts_with('-') && cardinality.as_str() != "0" {
        return Err(invalid().into());
    }
    Ok(cardinality)
}

pub(super) fn data_range_frame(
    tag: &str,
    attrs: &mut Attributes<'_>,
    base: &Base,
    terms: &mut Terms,
) -> Result<Kind, Error> {
    match tag {
        "Datatype" => Ok(Kind::NamedRange(terms.entity_iri(attrs, base)?)),
        "DataIntersectionOf" => Ok(Kind::CompoundRange(
            BooleanOperator::Intersection,
            Vec::new(),
        )),
        "DataUnionOf" => Ok(Kind::CompoundRange(BooleanOperator::Union, Vec::new())),
        "DataComplementOf" => Ok(Kind::CompoundRange(BooleanOperator::Complement, Vec::new())),
        "DataOneOf" => Ok(Kind::DataEnumeration(Vec::new())),
        "DatatypeRestriction" => Ok(Kind::DatatypeRestriction(None, Vec::new())),
        _ => Err(Error::misplaced("a data range")),
    }
}

pub(super) fn individual_frame(
    tag: &str,
    attrs: &mut Attributes<'_>,
    base: &Base,
    terms: &mut Terms,
    scope: Option<&Iri<String>>,
) -> Result<Kind, Error> {
    let individual = match tag {
        "NamedIndividual" => Individual::Named(terms.entity_iri(attrs, base)?),
        "AnonymousIndividual" => Individual::Anonymous(scoped_blank(attrs, terms, scope)?),
        _ => return Err(Error::misplaced("an individual")),
    };
    Ok(Kind::Individual(individual))
}

fn scoped_blank(
    attrs: &mut Attributes<'_>,
    terms: &mut Terms,
    scope: Option<&Iri<String>>,
) -> Result<BlankNodeId, Error> {
    let scope = scope.ok_or(Error::Unsupported(
        "anonymous individual requires caller scope",
    ))?;
    let label = attrs.required(AttributeName::NodeId)?;
    // The OWL API writes the label of a blank node, `_:x`, where the schema
    // has an `NCName`.
    let label = label.strip_prefix("_:").unwrap_or(&label);
    if !NcName::is_valid(label) {
        return Err(ElementProblem::NodeId(Excerpt::new(label)).into());
    }
    terms.text.charge(scope.as_str().len() + label.len())?;
    BlankNodeId::try_new(scope.clone(), label.to_owned())
        .map_err(|_| ElementProblem::NodeId(Excerpt::new(label)).into())
}

pub(super) fn annotation_value_frame(
    tag: &str,
    attrs: &mut Attributes<'_>,
    base: &Base,
    terms: &mut Terms,
    blank_node_scope: Option<&Iri<String>>,
) -> Result<Kind, Error> {
    match tag {
        "IRI" => Ok(Kind::TextValue(TextKind::Iri, String::new())),
        "AbbreviatedIRI" => Ok(Kind::TextValue(TextKind::AbbreviatedIri, String::new())),
        "Literal" => terms.literal_frame(attrs, base),
        "AnonymousIndividual" => Ok(Kind::AnnotationValue(AnnotationValue::AnonymousIndividual(
            scoped_blank(attrs, terms, blank_node_scope)?,
        ))),
        _ => Err(Error::misplaced(
            "an IRI, AbbreviatedIRI, AnonymousIndividual or Literal",
        )),
    }
}

pub(super) fn property_expression(
    tag: &str,
    attrs: &mut Attributes<'_>,
    base: &Base,
    terms: &mut Terms,
) -> Result<Kind, Error> {
    match tag {
        "ObjectInverseOf" => Ok(Kind::InverseProperty(None)),
        "ObjectProperty" => terms.entity_iri(attrs, base).map(Kind::NamedProperty),
        _ => Err(Error::misplaced("an object property")),
    }
}
