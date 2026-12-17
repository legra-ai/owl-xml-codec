//! Operand element classification shared by frames.

use iri_rfc3987::Iri;
use owl_structural_model::{AnnotationValue, BlankNodeId, Cardinality, Individual};

use super::attributes::*;
use super::frame::*;
use crate::{
    Error,
    prefix_table::{NcName, PrefixTable},
};

pub(super) fn class_expression(
    tag: &str,
    attrs: &mut Attributes,
    base: &Iri<String>,
    prefixes: &PrefixTable,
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

pub(super) fn data_range_frame(
    tag: &str,
    attrs: &mut Attributes,
    base: &Iri<String>,
    prefixes: &PrefixTable,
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

pub(super) fn individual_frame(
    tag: &str,
    attrs: &mut Attributes,
    base: &Iri<String>,
    prefixes: &PrefixTable,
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
    if !NcName::is_valid(&label) {
        return Err(Error::Syntax("nodeID must be an XML NCName"));
    }
    BlankNodeId::try_new(scope.clone(), label)
        .map_err(|_| Error::Syntax("invalid anonymous nodeID"))
}

pub(super) fn annotation_value_frame(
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

pub(super) fn property_expression(
    tag: &str,
    attrs: &mut Attributes,
    base: &Iri<String>,
    prefixes: &PrefixTable,
) -> Result<Kind, Error> {
    match tag {
        "ObjectInverseOf" => Ok(Kind::InverseProperty(None)),
        "ObjectProperty" => entity_iri(attrs, base, prefixes).map(Kind::NamedProperty),
        _ => Err(Error::Syntax("expected object property expression")),
    }
}
