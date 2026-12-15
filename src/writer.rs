use std::{collections::BTreeSet, convert::Infallible, io, num::NonZeroUsize};

use iri_rfc3987::{Iri, IriRef};
use owl_structural_model::{
    Axiom, ClassExpression, EntityKind, Individual, ObjectPropertyExpression,
    SubObjectPropertyExpression,
};
use tokio::io::{AsyncWrite, AsyncWriteExt};

use crate::{
    OntologyEvent,
    document::{OWL, Phase, ascii_prefix, check_text},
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
}

impl<W: AsyncWrite + Unpin> OwlXmlWriter<W> {
    pub fn new(sink: W, limits: WriteLimits) -> Self {
        Self {
            sink,
            limits,
            stage: Stage::Header,
            prefixes: BTreeSet::new(),
            stopped: false,
        }
    }

    /// Validate and write one event, awaiting the sink before returning.
    pub async fn write_event(&mut self, event: &OntologyEvent) -> Result<(), WriteError> {
        self.check_stopped()?;
        let mut output = Encoder {
            bytes: Vec::new(),
            limit: self.limits.event_bytes.get(),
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
                ascii_prefix::<Infallible>(name).map_err(|_| WriteError::PrefixDeclaration)?;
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
            (Stage::Members(_), OntologyEvent::Axiom(axiom)) => {
                output.axiom(axiom)?;
                Phase::Axiom
            }
            _ => return Err(WriteError::Order),
        };
        self.deliver(&output.bytes, false).await?;
        match event {
            OntologyEvent::Prefix { name, .. } => {
                self.prefixes.insert(name.clone());
            }
            OntologyEvent::Import(_) | OntologyEvent::Axiom(_) => self.prefixes.clear(),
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
}

impl Encoder {
    fn check_size(&self, bytes: usize) -> Result<(), WriteError> {
        if bytes > self.limit - self.bytes.len() {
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
        self.check_size(text.len())?;
        self.append(&quick_xml::escape::escape(text))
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
        if !axiom.annotations().is_empty() {
            return Err(WriteError::Unsupported("axiom annotations"));
        }
        match axiom {
            Axiom::Declaration { entity, .. } => {
                self.append("<Declaration>")?;
                self.entity(entity.kind(), entity.iri())?;
                self.append("</Declaration>\n")
            }
            Axiom::SubClassOf {
                sub_class: ClassExpression::Named(sub),
                super_class: ClassExpression::Named(sup),
                ..
            } => {
                self.append("<SubClassOf>")?;
                self.entity(EntityKind::Class, sub)?;
                self.entity(EntityKind::Class, sup)?;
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
            Axiom::ObjectPropertyDomain {
                property,
                domain: ClassExpression::Named(class),
                ..
            }
            | Axiom::ObjectPropertyRange {
                property,
                range: ClassExpression::Named(class),
                ..
            } => {
                let keyword = axiom.kind().functional_syntax_production();
                self.append("<")?;
                self.append(keyword)?;
                self.append(">")?;
                self.object_property(property)?;
                self.entity(EntityKind::Class, class)?;
                self.append("</")?;
                self.append(keyword)?;
                self.append(">\n")
            }
            Axiom::ObjectPropertyDomain { .. } | Axiom::ObjectPropertyRange { .. } => {
                Err(WriteError::Unsupported("complex class expression"))
            }
            Axiom::ClassAssertion {
                class: ClassExpression::Named(class),
                individual: Individual::Named(individual),
                ..
            } => {
                self.append("<ClassAssertion>")?;
                self.entity(EntityKind::Class, class)?;
                self.entity(EntityKind::NamedIndividual, individual)?;
                self.append("</ClassAssertion>\n")
            }
            Axiom::ObjectPropertyAssertion {
                property,
                source: Individual::Named(source),
                target: Individual::Named(target),
                ..
            } => {
                self.append("<ObjectPropertyAssertion>")?;
                self.object_property(property)?;
                self.entity(EntityKind::NamedIndividual, source)?;
                self.entity(EntityKind::NamedIndividual, target)?;
                self.append("</ObjectPropertyAssertion>\n")
            }
            Axiom::ClassAssertion { .. } => Err(WriteError::Unsupported(
                "complex class expression or anonymous individual",
            )),
            Axiom::ObjectPropertyAssertion { .. } => {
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
            Axiom::SubClassOf { .. } => Err(WriteError::Unsupported("complex class expression")),
            _ => Err(WriteError::Unsupported("axiom type")),
        }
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
            let ClassExpression::Named(iri) = class else {
                return Err(WriteError::Unsupported("complex class expression"));
            };
            self.entity(EntityKind::Class, iri)?;
        }
        self.append("</")?;
        self.append(tag)?;
        self.append(">\n")
    }
}
