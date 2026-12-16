use std::{collections::BTreeSet, convert::Infallible, io, num::NonZeroUsize};

use iri_rfc3987::{Iri, IriRef};
use owl_structural_model::{
    Annotation, AnnotationSubject, AnnotationValue, Axiom, BlankNodeId, ClassExpression, DataRange,
    EntityKind, Individual, ObjectPropertyExpression, SubObjectPropertyExpression,
};
use tokio::io::{AsyncWrite, AsyncWriteExt};

use crate::{
    OntologyEvent,
    document::{OWL, Phase, check_text, nc_name, prefix_name},
};

/// Limits on one encoded event and stored prefix declarations.
#[derive(Clone, Copy, Debug)]
pub struct WriteLimits {
    /// Maximum bytes per event, including XML escaping and markup.
    pub event_bytes: NonZeroUsize,
    /// Maximum number of distinct prefix declarations.
    pub prefixes: usize,
}

/// A sink, event-order, capability, or resource failure.
#[derive(Debug, thiserror::Error)]
pub enum WriteError {
    #[error("OWL/XML output I/O failed: {0}")]
    Io(#[source] io::Error),
    #[error("event is out of OWL/XML document order")]
    Order,
    #[error("unsupported OWL/XML output construct: {0}")]
    Unsupported(&'static str),
    #[error("encoded OWL/XML event exceeds the {limit}-byte budget")]
    EventLimit { limit: usize },
    #[error("OWL/XML prefix table exceeds {limit} declarations")]
    PrefixLimit { limit: usize },
    #[error("invalid or duplicate prefix declaration")]
    PrefixDeclaration,
    #[error("OWL/XML base resolution would change the absolute IRI")]
    IriResolution,
    #[error("writer stopped after an unsuccessful or interrupted sink operation")]
    Stopped,
}

enum Stage {
    Header,
    Members(Phase),
    Closed,
}

/// Write one bounded UTF-8 OWL/XML document to an asynchronous sink.
///
/// Reject an invalid event before writing it. An I/O error or a cancelled
/// write stops the writer because part of the event may have reached the sink.
pub struct OwlXmlWriter<W> {
    sink: W,
    limits: WriteLimits,
    stage: Stage,
    prefixes: BTreeSet<String>,
    stopped: bool,
    blank_scope: Option<Iri<String>>,
}

impl<W: AsyncWrite + Unpin> OwlXmlWriter<W> {
    pub fn new(sink: W, limits: WriteLimits) -> Self {
        Self {
            sink,
            limits,
            stage: Stage::Header,
            prefixes: BTreeSet::new(),
            stopped: false,
            blank_scope: None,
        }
    }

    /// Validate and write one event, awaiting the sink before returning.
    pub async fn write_event(&mut self, event: &OntologyEvent) -> Result<(), WriteError> {
        self.check_stopped()?;
        let mut output = Encoder {
            bytes: Vec::new(),
            limit: self.limits.event_bytes.get(),
            reserved: 0,
            blank_scope: self.blank_scope.clone(),
        };
        let next = match (&self.stage, event) {
            (Stage::Header, OntologyEvent::Ontology(id)) => {
                output.append("<Ontology")?;
                output.attribute("xmlns", OWL)?;
                if let Some(ontology) = id.ontology_iri() {
                    output.iri_attribute("ontologyIRI", ontology)?;
                }
                if let Some(version) = id.version_iri() {
                    output.iri_attribute("versionIRI", version)?;
                }
                output.append(">\n")?;
                Phase::Prefix
            }
            (Stage::Members(Phase::Prefix), OntologyEvent::Prefix { name, iri }) => {
                output.check_size(name.len())?;
                prefix_name::<Infallible>(name).map_err(|_| WriteError::PrefixDeclaration)?;
                if self.prefixes.contains(name) {
                    return Err(WriteError::PrefixDeclaration);
                }
                if self.prefixes.len() == self.limits.prefixes {
                    return Err(WriteError::PrefixLimit {
                        limit: self.limits.prefixes,
                    });
                }
                output.append("<Prefix")?;
                output.attribute("name", name)?;
                output.iri_attribute("IRI", iri)?;
                output.append("/>\n")?;
                Phase::Prefix
            }
            (Stage::Members(Phase::Prefix | Phase::Import), OntologyEvent::Import(iri)) => {
                output.append("<Import>")?;
                output.iri(iri)?;
                output.append("</Import>\n")?;
                Phase::Import
            }
            (
                Stage::Members(Phase::Prefix | Phase::Import | Phase::Annotation),
                OntologyEvent::OntologyAnnotation(annotation),
            ) => {
                output.annotation(annotation, 1)?;
                output.append("\n")?;
                Phase::Annotation
            }
            (Stage::Members(_), OntologyEvent::Axiom(axiom)) => {
                output.axiom(axiom)?;
                Phase::Axiom
            }
            _ => return Err(WriteError::Order),
        };
        self.deliver(&output.bytes, false).await?;
        self.blank_scope = output.blank_scope;
        match event {
            OntologyEvent::Prefix { name, .. } => {
                self.prefixes.insert(name.clone());
            }
            OntologyEvent::Import(_)
            | OntologyEvent::OntologyAnnotation(_)
            | OntologyEvent::Axiom(_) => {
                self.prefixes.clear();
            }
            OntologyEvent::Ontology(_) => {}
        }
        self.stage = Stage::Members(next);
        Ok(())
    }

    /// Close the ontology element and flush the sink.
    pub async fn finish(&mut self) -> Result<(), WriteError> {
        self.check_stopped()?;
        if !matches!(self.stage, Stage::Members(_)) {
            return Err(WriteError::Order);
        }
        const CLOSE: &[u8] = b"</Ontology>\n";
        let limit = self.limits.event_bytes.get();
        if CLOSE.len() > limit {
            return Err(WriteError::EventLimit { limit });
        }
        self.deliver(CLOSE, true).await?;
        self.prefixes.clear();
        self.stage = Stage::Closed;
        Ok(())
    }

    /// Recover the sink without completing or flushing the document.
    pub fn into_inner(self) -> W {
        self.sink
    }

    fn check_stopped(&self) -> Result<(), WriteError> {
        if self.stopped {
            return Err(WriteError::Stopped);
        }
        Ok(())
    }

    async fn deliver(&mut self, bytes: &[u8], flush: bool) -> Result<(), WriteError> {
        self.stopped = true;
        self.sink.write_all(bytes).await.map_err(WriteError::Io)?;
        if flush {
            self.sink.flush().await.map_err(WriteError::Io)?;
        }
        self.stopped = false;
        Ok(())
    }
}

struct Encoder {
    bytes: Vec<u8>,
    limit: usize,
    reserved: usize,
    blank_scope: Option<Iri<String>>,
}

impl Encoder {
    fn check_size(&self, bytes: usize) -> Result<(), WriteError> {
        if bytes > self.limit - self.reserved - self.bytes.len() {
            return Err(WriteError::EventLimit { limit: self.limit });
        }
        Ok(())
    }

    fn append(&mut self, text: &str) -> Result<(), WriteError> {
        self.check_size(text.len())?;
        self.bytes.extend_from_slice(text.as_bytes());
        Ok(())
    }

    fn escaped(&mut self, text: &str) -> Result<(), WriteError> {
        // Append bounded fragments directly: do not allocate an expanded temporary.
        for c in text.chars() {
            match c {
                '&' => self.append("&amp;")?,
                '<' => self.append("&lt;")?,
                '>' => self.append("&gt;")?,
                '\"' => self.append("&quot;")?,
                '\'' => self.append("&apos;")?,
                _ => {
                    let mut bytes = [0; 4];
                    self.append(c.encode_utf8(&mut bytes))?;
                }
            }
        }
        Ok(())
    }

    fn attribute(&mut self, name: &str, value: &str) -> Result<(), WriteError> {
        self.append(" ")?;
        self.append(name)?;
        self.append("=\"")?;
        self.escaped(value)?;
        self.append("\"")
    }

    fn iri_attribute(&mut self, name: &str, iri: &Iri<String>) -> Result<(), WriteError> {
        self.append(" ")?;
        self.append(name)?;
        self.append("=\"")?;
        self.iri(iri)?;
        self.append("\"")
    }

    fn iri(&mut self, iri: &Iri<String>) -> Result<(), WriteError> {
        let value = iri.as_str();
        self.check_size(value.len())?;
        check_text::<Infallible>(value).map_err(|_| WriteError::Unsupported("XML character"))?;
        // Relative resolution cannot use the caller's document base here.
        // An absolute reference may still have dot segments removed by the
        // resolver. Refuse that transformation instead of changing identity.
        let base = Iri::parse("urn:owl-xml:base").expect("valid static absolute IRI");
        let resolved = IriRef::parse(value)
            .map_err(|_| WriteError::IriResolution)?
            .resolve_against(&base)
            .map_err(|_| WriteError::IriResolution)?;
        if resolved.as_str() != value {
            return Err(WriteError::IriResolution);
        }
        self.escaped(value)
    }

    fn entity(&mut self, kind: EntityKind, iri: &Iri<String>) -> Result<(), WriteError> {
        self.append("<")?;
        self.append(match kind {
            EntityKind::Class => "Class",
            EntityKind::Datatype => "Datatype",
            EntityKind::ObjectProperty => "ObjectProperty",
            EntityKind::DataProperty => "DataProperty",
            EntityKind::AnnotationProperty => "AnnotationProperty",
            EntityKind::NamedIndividual => "NamedIndividual",
        })?;
        self.iri_attribute("IRI", iri)?;
        self.append("/>")
    }

    fn axiom(&mut self, axiom: &Axiom) -> Result<(), WriteError> {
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
                reserved: self.bytes.len(),
                blank_scope: self.blank_scope.clone(),
            };
            for value in axiom.annotations().as_slice() {
                annotation.annotation(value, 1)?;
            }
            self.blank_scope = annotation.blank_scope;
            self.bytes.splice(close..close, annotation.bytes);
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

    fn data_range(&mut self, range: &DataRange, depth: usize) -> Result<(), WriteError> {
        if depth > 64 {
            return Err(WriteError::Unsupported("nesting depth exceeds 64"));
        }
        let operands = match range {
            DataRange::Datatype(iri) => return self.entity(EntityKind::Datatype, iri),
            DataRange::DataIntersectionOf(operands) | DataRange::DataUnionOf(operands) => {
                operands.as_slice()
            }
            DataRange::DataComplementOf(operand) => std::slice::from_ref(operand.as_ref()),
            DataRange::DataOneOf(literals) => {
                self.append("<DataOneOf>")?;
                for literal in literals.as_slice() {
                    self.literal(literal)?;
                }
                return self.append("</DataOneOf>");
            }
            DataRange::DatatypeRestriction {
                datatype,
                restrictions,
            } => {
                self.append("<DatatypeRestriction>")?;
                self.entity(EntityKind::Datatype, datatype)?;
                for restriction in restrictions.as_slice() {
                    self.append("<FacetRestriction")?;
                    self.iri_attribute("facet", restriction.facet())?;
                    self.append(">")?;
                    self.literal(restriction.value())?;
                    self.append("</FacetRestriction>")?;
                }
                return self.append("</DatatypeRestriction>");
            }
        };
        let tag = range.kind().functional_syntax_production();
        self.append("<")?;
        self.append(tag)?;
        self.append(">")?;
        for operand in operands {
            self.data_range(operand, depth + 1)?;
        }
        self.append("</")?;
        self.append(tag)?;
        self.append(">")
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
                    let Individual::Named(iri) = individual else {
                        return Err(WriteError::Unsupported("anonymous individual"));
                    };
                    self.entity(EntityKind::NamedIndividual, iri)?;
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
                        self.annotation_blank(blank)?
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
                source: Individual::Named(source),
                value,
                ..
            }
            | Axiom::NegativeDataPropertyAssertion {
                property,
                source: Individual::Named(source),
                value,
                ..
            } => {
                let tag = axiom.kind().functional_syntax_production();
                self.append("<")?;
                self.append(tag)?;
                self.append(">")?;
                self.entity(EntityKind::DataProperty, property)?;
                self.entity(EntityKind::NamedIndividual, source)?;
                self.literal(value)?;
                self.append("</")?;
                self.append(tag)?;
                self.append(">\n")
            }
            Axiom::ClassAssertion {
                class,
                individual: Individual::Named(individual),
                ..
            } => {
                self.append("<ClassAssertion>")?;
                self.class_expression(class, 1)?;
                self.entity(EntityKind::NamedIndividual, individual)?;
                self.append("</ClassAssertion>\n")
            }
            Axiom::ObjectPropertyAssertion {
                property,
                source: Individual::Named(source),
                target: Individual::Named(target),
                ..
            }
            | Axiom::NegativeObjectPropertyAssertion {
                property,
                source: Individual::Named(source),
                target: Individual::Named(target),
                ..
            } => {
                let tag = axiom.kind().functional_syntax_production();
                self.append("<")?;
                self.append(tag)?;
                self.append(">")?;
                self.object_property(property)?;
                self.entity(EntityKind::NamedIndividual, source)?;
                self.entity(EntityKind::NamedIndividual, target)?;
                self.append("</")?;
                self.append(tag)?;
                self.append(">\n")
            }
            Axiom::ClassAssertion { .. } => Err(WriteError::Unsupported("anonymous individual")),
            Axiom::ObjectPropertyAssertion { .. }
            | Axiom::NegativeObjectPropertyAssertion { .. } => {
                Err(WriteError::Unsupported("anonymous individual"))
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
            _ => Err(WriteError::Unsupported("axiom type")),
        }
    }
    fn class_expression(
        &mut self,
        expression: &ClassExpression,
        depth: usize,
    ) -> Result<(), WriteError> {
        if depth > 64 {
            return Err(WriteError::Unsupported("nesting depth exceeds 64"));
        }
        match expression {
            ClassExpression::Named(v) => self.entity(EntityKind::Class, v),
            ClassExpression::ObjectIntersectionOf(operands)
            | ClassExpression::ObjectUnionOf(operands) => {
                self.boolean_class(expression, operands.as_slice(), depth)
            }
            ClassExpression::ObjectComplementOf(operand) => {
                self.boolean_class(expression, std::slice::from_ref(operand.as_ref()), depth)
            }
            ClassExpression::ObjectSomeValuesFrom { property, filler }
            | ClassExpression::ObjectAllValuesFrom { property, filler } => {
                let name = expression.kind().functional_syntax_production();
                self.append("<")?;
                self.append(name)?;
                self.append(">")?;
                self.object_property(property)?;
                self.class_expression(filler, depth + 1)?;
                self.append("</")?;
                self.append(name)?;
                self.append(">")
            }
            ClassExpression::ObjectMinCardinality {
                cardinality,
                property,
                filler,
            }
            | ClassExpression::ObjectMaxCardinality {
                cardinality,
                property,
                filler,
            }
            | ClassExpression::ObjectExactCardinality {
                cardinality,
                property,
                filler,
            } => {
                let tag = expression.kind().functional_syntax_production();
                self.append("<")?;
                self.append(tag)?;
                self.attribute("cardinality", cardinality.as_str())?;
                self.append(">")?;
                self.object_property(property)?;
                self.class_expression(filler, depth + 1)?;
                self.append("</")?;
                self.append(tag)?;
                self.append(">")
            }
            ClassExpression::ObjectOneOf(individuals) => {
                self.append("<ObjectOneOf>")?;
                for individual in individuals.as_slice() {
                    let Individual::Named(iri) = individual else {
                        return Err(WriteError::Unsupported("anonymous individual"));
                    };
                    self.entity(EntityKind::NamedIndividual, iri)?;
                }
                self.append("</ObjectOneOf>")
            }
            ClassExpression::DataSomeValuesFrom { properties, range }
            | ClassExpression::DataAllValuesFrom { properties, range } => {
                let tag = expression.kind().functional_syntax_production();
                self.append("<")?;
                self.append(tag)?;
                self.append(">")?;
                for property in properties.as_slice() {
                    self.entity(EntityKind::DataProperty, property)?;
                }
                self.data_range(range, depth + 1)?;
                self.append("</")?;
                self.append(tag)?;
                self.append(">")
            }
            ClassExpression::DataMinCardinality {
                cardinality,
                property,
                range,
            }
            | ClassExpression::DataMaxCardinality {
                cardinality,
                property,
                range,
            }
            | ClassExpression::DataExactCardinality {
                cardinality,
                property,
                range,
            } => {
                let tag = expression.kind().functional_syntax_production();
                self.append("<")?;
                self.append(tag)?;
                self.attribute("cardinality", cardinality.as_str())?;
                self.append(">")?;
                self.entity(EntityKind::DataProperty, property)?;
                self.data_range(range, depth + 1)?;
                self.append("</")?;
                self.append(tag)?;
                self.append(">")
            }
            ClassExpression::DataHasValue { property, value } => {
                self.append("<DataHasValue>")?;
                self.entity(EntityKind::DataProperty, property)?;
                self.literal(value)?;
                self.append("</DataHasValue>")
            }
            ClassExpression::ObjectHasValue {
                property,
                individual: owl_structural_model::Individual::Named(individual),
            } => {
                self.append("<ObjectHasValue>")?;
                self.object_property(property)?;
                self.entity(EntityKind::NamedIndividual, individual)?;
                self.append("</ObjectHasValue>")
            }
            ClassExpression::ObjectHasSelf { property } => {
                self.append("<ObjectHasSelf>")?;
                self.object_property(property)?;
                self.append("</ObjectHasSelf>")
            }
            _ => Err(WriteError::Unsupported("class expression")),
        }
    }

    fn boolean_class(
        &mut self,
        expression: &ClassExpression,
        operands: &[ClassExpression],
        depth: usize,
    ) -> Result<(), WriteError> {
        let tag = expression.kind().functional_syntax_production();
        self.append("<")?;
        self.append(tag)?;
        self.append(">")?;
        for operand in operands {
            self.class_expression(operand, depth + 1)?;
        }
        self.append("</")?;
        self.append(tag)?;
        self.append(">")
    }

    fn annotation(&mut self, annotation: &Annotation, depth: usize) -> Result<(), WriteError> {
        if depth > 64 {
            return Err(WriteError::Unsupported("annotation depth exceeds 64"));
        }
        self.append("<Annotation>")?;
        for nested in annotation.annotations().as_slice() {
            self.annotation(nested, depth + 1)?;
        }
        self.entity(EntityKind::AnnotationProperty, annotation.property())?;
        self.annotation_value(annotation.value())?;
        self.append("</Annotation>")
    }

    fn annotation_value(&mut self, value: &AnnotationValue) -> Result<(), WriteError> {
        match value {
            AnnotationValue::Iri(iri) => self.annotation_iri(iri),
            AnnotationValue::AnonymousIndividual(blank) => self.annotation_blank(blank),
            AnnotationValue::Literal(literal) => self.literal(literal),
        }
    }

    fn annotation_iri(&mut self, value: &Iri<String>) -> Result<(), WriteError> {
        self.append("<IRI>")?;
        self.iri(value)?;
        self.append("</IRI>")
    }

    fn annotation_blank(&mut self, value: &BlankNodeId) -> Result<(), WriteError> {
        self.check_size(value.scope().as_str().len())?;
        if !nc_name(value.label()) {
            return Err(WriteError::Unsupported("nodeID must be an XML NCName"));
        }
        if self
            .blank_scope
            .as_ref()
            .is_some_and(|scope| scope != value.scope())
        {
            return Err(WriteError::Unsupported(
                "multiple anonymous individual scopes in one document",
            ));
        }
        self.blank_scope = Some(value.scope().clone());
        self.append("<AnonymousIndividual")?;
        self.attribute("nodeID", value.label())?;
        self.append("/>")
    }

    fn literal(&mut self, v: &owl_structural_model::OwlLiteral) -> Result<(), WriteError> {
        check_text::<Infallible>(v.lexical())
            .map_err(|_| WriteError::Unsupported("XML character"))?;
        self.append("<Literal")?;
        match v.metadata().facets() {
            rdf_structural_model::LiteralFacets::None => {
                self.iri_attribute("datatypeIRI", v.metadata().datatype())?
            }
            rdf_structural_model::LiteralFacets::Language(tag) => {
                self.attribute("xml:lang", tag.as_str())?
            }
            rdf_structural_model::LiteralFacets::Directional { .. } => {
                return Err(WriteError::Unsupported(
                    "directional literal has no OWL/XML representation",
                ));
            }
        }
        self.append(">")?;
        // Character references preserve CR through XML line-ending normalization.
        for piece in v.lexical().split_inclusive('\r') {
            self.escaped(piece.strip_suffix('\r').unwrap_or(piece))?;
            if piece.ends_with('\r') {
                self.append("&#13;")?;
            }
        }
        self.append("</Literal>")?;
        Ok(())
    }

    fn property_axiom<'a>(
        &mut self,
        tag: &str,
        properties: impl IntoIterator<Item = &'a ObjectPropertyExpression>,
    ) -> Result<(), WriteError> {
        self.append("<")?;
        self.append(tag)?;
        self.append(">")?;
        for property in properties {
            self.object_property(property)?;
        }
        self.append("</")?;
        self.append(tag)?;
        self.append(">\n")
    }

    fn object_property(&mut self, property: &ObjectPropertyExpression) -> Result<(), WriteError> {
        match property {
            ObjectPropertyExpression::Named(iri) => self.entity(EntityKind::ObjectProperty, iri),
            ObjectPropertyExpression::InverseOf(iri) => {
                self.append("<ObjectInverseOf>")?;
                self.entity(EntityKind::ObjectProperty, iri)?;
                self.append("</ObjectInverseOf>")
            }
        }
    }

    fn class_list(
        &mut self,
        tag: &str,
        head: Option<&Iri<String>>,
        classes: &[ClassExpression],
    ) -> Result<(), WriteError> {
        self.append("<")?;
        self.append(tag)?;
        self.append(">")?;
        if let Some(head) = head {
            self.entity(EntityKind::Class, head)?;
        }
        for class in classes {
            self.class_expression(class, 1)?;
        }
        self.append("</")?;
        self.append(tag)?;
        self.append(">\n")
    }
}
