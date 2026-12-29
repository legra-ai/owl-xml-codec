//! Axiom encoding.

use iri_rfc3987::Iri;
use owl_structural_model::{
    AnnotationSubject, Axiom, DataRange, EntityKind, SubObjectPropertyExpression,
};

use super::encoder::Encoder;
use super::limits::WriteError;

impl Encoder<'_> {
    pub(super) fn axiom(&mut self, axiom: &Axiom) -> Result<(), WriteError> {
        // The wrapper is shared across supported families so annotations always precede operands.
        let start = self.bytes.len();
        self.axiom_body(axiom)?;
        if !axiom.annotations().is_empty() {
            let close = self.bytes[start..]
                .iter()
                .position(|b| *b == b'>')
                .expect("axiom opening element")
                + start
                + 1;
            let mut annotation = Encoder {
                bytes: Vec::new(),
                limit: self.limit,
                max_depth: self.max_depth,
                reserved: self.bytes.len(),
                margin: self.margin,
                blank_scope: self.blank_scope.take(),
                prefixes: self.prefixes,
                characters: &mut *self.characters,
                has_plain_strings: self.has_plain_strings,
                plain_strings: 0,
            };
            let written = axiom
                .annotations()
                .as_slice()
                .iter()
                .try_for_each(|value| annotation.annotation(value, 1));
            let Encoder {
                bytes,
                blank_scope,
                plain_strings,
                ..
            } = annotation;
            self.blank_scope = blank_scope;
            self.plain_strings += plain_strings;
            written?;
            self.bytes.splice(close..close, bytes);
        }
        Ok(())
    }

    fn range_axiom(
        &mut self,
        tag: &str,
        head_kind: EntityKind,
        head: &Iri<String>,
        range: &DataRange,
    ) -> Result<(), WriteError> {
        self.append("<")?;
        self.append(tag)?;
        self.append(">")?;
        self.entity(head_kind, head)?;
        self.data_range(range, 1)?;
        self.append("</")?;
        self.append(tag)?;
        self.append(">\n")
    }

    /// Encode a range and those in it. Only this recurses, and it leaves the
    /// rest to others, so that a level takes little stack.
    pub(super) fn data_range(&mut self, range: &DataRange, depth: usize) -> Result<(), WriteError> {
        if depth > self.max_depth {
            return Err(WriteError::Unsupported("nesting depth limit"));
        }
        if let DataRange::Datatype(iri) | DataRange::NaryDatatype { datatype: iri, .. } = range {
            return self.entity(EntityKind::Datatype, iri);
        }
        self.open_range(range)?;
        let operands = match range {
            DataRange::DataIntersectionOf(operands) | DataRange::DataUnionOf(operands) => {
                operands.as_slice()
            }
            DataRange::DataComplementOf(operand) => std::slice::from_ref(operand.as_ref()),
            _ => &[],
        };
        for operand in operands {
            self.data_range(operand, depth + 1)?;
        }
        self.close(range.kind().functional_syntax_production())
    }

    /// The start tag of a range, and what in it does not nest.
    fn open_range(&mut self, range: &DataRange) -> Result<(), WriteError> {
        self.append("<")?;
        self.append(range.kind().functional_syntax_production())?;
        self.append(">")?;
        match range {
            DataRange::DataOneOf(literals) => {
                for literal in literals.as_slice() {
                    self.literal(literal)?;
                }
            }
            DataRange::DatatypeRestriction {
                datatype,
                restrictions,
            } => {
                self.entity(EntityKind::Datatype, datatype)?;
                for restriction in restrictions.as_slice() {
                    self.append("<FacetRestriction")?;
                    self.iri_attribute("facet", restriction.facet())?;
                    self.append(">")?;
                    self.literal(restriction.value())?;
                    self.append("</FacetRestriction>")?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn data_schema_axiom(
        &mut self,
        tag: &str,
        property: &Iri<String>,
        target: Option<(EntityKind, &Iri<String>)>,
    ) -> Result<(), WriteError> {
        self.append("<")?;
        self.append(tag)?;
        self.append(">")?;
        self.entity(EntityKind::DataProperty, property)?;
        if let Some((kind, iri)) = target {
            self.entity(kind, iri)?;
        }
        self.append("</")?;
        self.append(tag)?;
        self.append(">\n")
    }

    fn axiom_body(&mut self, axiom: &Axiom) -> Result<(), WriteError> {
        match axiom {
            Axiom::Declaration { entity, .. } => {
                self.append("<Declaration>")?;
                self.entity(entity.kind(), entity.iri())?;
                self.append("</Declaration>\n")
            }
            Axiom::SubClassOf {
                sub_class: sub,
                super_class: sup,
                ..
            } => {
                self.append("<SubClassOf>")?;
                self.class_expression(sub, 1)?;
                self.class_expression(sup, 1)?;
                self.append("</SubClassOf>\n")
            }
            Axiom::EquivalentClasses { classes, .. } => {
                self.class_list("EquivalentClasses", None, classes.as_slice())
            }
            Axiom::DisjointClasses { classes, .. } => {
                self.class_list("DisjointClasses", None, classes.as_slice())
            }
            Axiom::DisjointUnion { class, classes, .. } => {
                self.class_list("DisjointUnion", Some(class), classes.as_slice())
            }
            Axiom::SubObjectPropertyOf {
                sub_property: SubObjectPropertyExpression::Property(sub),
                super_property: sup,
                ..
            } => self.property_axiom("SubObjectPropertyOf", [sub, sup]),
            Axiom::SubObjectPropertyOf {
                sub_property: SubObjectPropertyExpression::Chain(chain),
                super_property,
                ..
            } => {
                self.append("<SubObjectPropertyOf><ObjectPropertyChain>")?;
                for member in chain.as_slice() {
                    self.object_property(member)?;
                }
                self.append("</ObjectPropertyChain>")?;
                self.object_property(super_property)?;
                self.append("</SubObjectPropertyOf>\n")
            }
            Axiom::InverseObjectProperties { properties, .. } => {
                self.property_axiom("InverseObjectProperties", properties.as_slice())
            }
            Axiom::EquivalentObjectProperties { properties, .. }
            | Axiom::DisjointObjectProperties { properties, .. } => self.property_axiom(
                axiom.kind().functional_syntax_production(),
                properties.as_slice(),
            ),
            Axiom::ObjectPropertyDomain {
                property,
                domain: class,
                ..
            }
            | Axiom::ObjectPropertyRange {
                property,
                range: class,
                ..
            } => {
                let keyword = axiom.kind().functional_syntax_production();
                self.append("<")?;
                self.append(keyword)?;
                self.append(">")?;
                self.object_property(property)?;
                self.class_expression(class, 1)?;
                self.append("</")?;
                self.append(keyword)?;
                self.append(">\n")
            }
            Axiom::SameIndividual { individuals, .. }
            | Axiom::DifferentIndividuals { individuals, .. } => {
                let keyword = axiom.kind().functional_syntax_production();
                self.append("<")?;
                self.append(keyword)?;
                self.append(">")?;
                for individual in individuals.as_slice() {
                    self.individual(individual)?;
                }
                self.append("</")?;
                self.append(keyword)?;
                self.append(">\n")
            }
            Axiom::SubDataPropertyOf {
                sub_property,
                super_property,
                ..
            } => self.data_schema_axiom(
                "SubDataPropertyOf",
                sub_property,
                Some((EntityKind::DataProperty, super_property)),
            ),
            Axiom::EquivalentDataProperties { properties, .. }
            | Axiom::DisjointDataProperties { properties, .. } => {
                let tag = axiom.kind().functional_syntax_production();
                self.append("<")?;
                self.append(tag)?;
                self.append(">")?;
                for property in properties.as_slice() {
                    self.entity(EntityKind::DataProperty, property)?;
                }
                self.append("</")?;
                self.append(tag)?;
                self.append(">\n")
            }
            Axiom::DataPropertyDomain {
                property, domain, ..
            } => {
                self.append("<DataPropertyDomain>")?;
                self.entity(EntityKind::DataProperty, property)?;
                self.class_expression(domain, 1)?;
                self.append("</DataPropertyDomain>\n")
            }
            Axiom::DataPropertyRange {
                property, range, ..
            } => self.range_axiom(
                "DataPropertyRange",
                EntityKind::DataProperty,
                property,
                range,
            ),
            Axiom::AnnotationAssertion {
                property,
                subject,
                value,
                ..
            } => {
                self.append("<AnnotationAssertion>")?;
                self.entity(EntityKind::AnnotationProperty, property)?;
                match subject {
                    AnnotationSubject::Iri(iri) => self.annotation_iri(iri)?,
                    AnnotationSubject::AnonymousIndividual(blank) => {
                        self.anonymous_individual(blank)?
                    }
                }
                self.annotation_value(value)?;
                self.append("</AnnotationAssertion>\n")
            }
            Axiom::SubAnnotationPropertyOf {
                sub_property,
                super_property,
                ..
            } => {
                self.append("<SubAnnotationPropertyOf>")?;
                self.entity(EntityKind::AnnotationProperty, sub_property)?;
                self.entity(EntityKind::AnnotationProperty, super_property)?;
                self.append("</SubAnnotationPropertyOf>\n")
            }
            Axiom::AnnotationPropertyDomain {
                property,
                domain: target,
                ..
            }
            | Axiom::AnnotationPropertyRange {
                property,
                range: target,
                ..
            } => {
                let tag = axiom.kind().functional_syntax_production();
                self.append("<")?;
                self.append(tag)?;
                self.append(">")?;
                self.entity(EntityKind::AnnotationProperty, property)?;
                self.annotation_iri(target)?;
                self.append("</")?;
                self.append(tag)?;
                self.append(">\n")
            }
            Axiom::HasKey {
                class, properties, ..
            } => {
                self.append("<HasKey>")?;
                self.class_expression(class, 1)?;
                for property in properties.object_properties() {
                    self.object_property(property)?;
                }
                for property in properties.data_properties() {
                    self.entity(EntityKind::DataProperty, property)?;
                }
                self.append("</HasKey>\n")
            }
            Axiom::DatatypeDefinition {
                datatype, range, ..
            } => self.range_axiom("DatatypeDefinition", EntityKind::Datatype, datatype, range),
            Axiom::FunctionalDataProperty { property, .. } => {
                self.data_schema_axiom("FunctionalDataProperty", property, None)
            }
            Axiom::DataPropertyAssertion {
                property,
                source,
                value,
                ..
            }
            | Axiom::NegativeDataPropertyAssertion {
                property,
                source,
                value,
                ..
            } => {
                let tag = axiom.kind().functional_syntax_production();
                self.append("<")?;
                self.append(tag)?;
                self.append(">")?;
                self.entity(EntityKind::DataProperty, property)?;
                self.individual(source)?;
                self.literal(value)?;
                self.append("</")?;
                self.append(tag)?;
                self.append(">\n")
            }
            Axiom::ClassAssertion {
                class, individual, ..
            } => {
                self.append("<ClassAssertion>")?;
                self.class_expression(class, 1)?;
                self.individual(individual)?;
                self.append("</ClassAssertion>\n")
            }
            Axiom::ObjectPropertyAssertion {
                property,
                source,
                target,
                ..
            }
            | Axiom::NegativeObjectPropertyAssertion {
                property,
                source,
                target,
                ..
            } => {
                let tag = axiom.kind().functional_syntax_production();
                self.append("<")?;
                self.append(tag)?;
                self.append(">")?;
                self.object_property(property)?;
                self.individual(source)?;
                self.individual(target)?;
                self.append("</")?;
                self.append(tag)?;
                self.append(">\n")
            }
            Axiom::FunctionalObjectProperty { property, .. }
            | Axiom::InverseFunctionalObjectProperty { property, .. }
            | Axiom::ReflexiveObjectProperty { property, .. }
            | Axiom::IrreflexiveObjectProperty { property, .. }
            | Axiom::SymmetricObjectProperty { property, .. }
            | Axiom::AsymmetricObjectProperty { property, .. }
            | Axiom::TransitiveObjectProperty { property, .. } => {
                self.property_axiom(axiom.kind().functional_syntax_production(), [property])
            }
        }
    }
}
