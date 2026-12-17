//! Per-event encoder: escaping, IRIs, annotations, individuals and literals.

use iri_namespace::Abbreviation;
use iri_rfc3987::{Iri, IriRef};
use owl_structural_model::{
    Annotation, AnnotationValue, BlankNodeId, ClassExpression, EntityKind, Individual,
    ObjectPropertyExpression,
};

use super::limits::WriteError;
use crate::{
    document::check_text,
    prefix_table::{NcName, PrefixTable},
};

pub(super) struct Encoder<'p> {
    // bounded: one encoded event, capped by `WriteLimits::event_bytes`.
    pub(super) bytes: Vec<u8>,
    pub(super) limit: usize,
    pub(super) reserved: usize,
    pub(super) blank_scope: Option<Iri<String>>,
    pub(super) prefixes: &'p PrefixTable,
}

impl Encoder<'_> {
    pub(super) fn check_size(&self, bytes: usize) -> Result<(), WriteError> {
        if bytes > self.limit - self.reserved - self.bytes.len() {
            return Err(WriteError::EventLimit { limit: self.limit });
        }
        Ok(())
    }

    pub(super) fn append(&mut self, text: &str) -> Result<(), WriteError> {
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

    pub(super) fn attribute(&mut self, name: &str, value: &str) -> Result<(), WriteError> {
        self.append(" ")?;
        self.append(name)?;
        self.append("=\"")?;
        self.escaped(value)?;
        self.append("\"")
    }

    pub(super) fn iri_attribute(
        &mut self,
        name: &str,
        iri: &Iri<String>,
    ) -> Result<(), WriteError> {
        self.append(" ")?;
        self.append(name)?;
        self.append("=\"")?;
        self.iri(iri)?;
        self.append("\"")
    }

    pub(super) fn iri(&mut self, iri: &Iri<String>) -> Result<(), WriteError> {
        let value = iri.as_str();
        self.check_size(value.len())?;
        check_text(value).map_err(|_| WriteError::Unsupported("XML character"))?;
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

    pub(super) fn entity(&mut self, kind: EntityKind, iri: &Iri<String>) -> Result<(), WriteError> {
        self.append("<")?;
        self.append(match kind {
            EntityKind::Class => "Class",
            EntityKind::Datatype => "Datatype",
            EntityKind::ObjectProperty => "ObjectProperty",
            EntityKind::DataProperty => "DataProperty",
            EntityKind::AnnotationProperty => "AnnotationProperty",
            EntityKind::NamedIndividual => "NamedIndividual",
        })?;
        match self.prefixes.abbreviate(iri) {
            abbreviation @ Abbreviation::Prefixed { .. } => {
                self.attribute("abbreviatedIRI", &PrefixTable::render(&abbreviation))?;
            }
            Abbreviation::Relative(_) | Abbreviation::Full { .. } => {
                self.iri_attribute("IRI", iri)?;
            }
        }
        self.append("/>")
    }
}

impl Encoder<'_> {
    pub(super) fn annotation(
        &mut self,
        annotation: &Annotation,
        depth: usize,
    ) -> Result<(), WriteError> {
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

    pub(super) fn annotation_value(&mut self, value: &AnnotationValue) -> Result<(), WriteError> {
        match value {
            AnnotationValue::Iri(iri) => self.annotation_iri(iri),
            AnnotationValue::AnonymousIndividual(blank) => self.anonymous_individual(blank),
            AnnotationValue::Literal(literal) => self.literal(literal),
        }
    }

    pub(super) fn annotation_iri(&mut self, value: &Iri<String>) -> Result<(), WriteError> {
        if let abbreviation @ Abbreviation::Prefixed { .. } = self.prefixes.abbreviate(value) {
            self.append("<AbbreviatedIRI>")?;
            self.escaped(&PrefixTable::render(&abbreviation))?;
            return self.append("</AbbreviatedIRI>");
        }
        self.append("<IRI>")?;
        self.iri(value)?;
        self.append("</IRI>")
    }

    pub(super) fn individual(&mut self, value: &Individual) -> Result<(), WriteError> {
        match value {
            Individual::Named(iri) => self.entity(EntityKind::NamedIndividual, iri),
            Individual::Anonymous(blank) => self.anonymous_individual(blank),
        }
    }

    pub(super) fn anonymous_individual(&mut self, value: &BlankNodeId) -> Result<(), WriteError> {
        self.check_size(value.scope().as_str().len())?;
        if !NcName::is_valid(value.label()) {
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

    pub(super) fn literal(
        &mut self,
        v: &owl_structural_model::OwlLiteral,
    ) -> Result<(), WriteError> {
        check_text(v.lexical()).map_err(|_| WriteError::Unsupported("XML character"))?;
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

    pub(super) fn property_axiom<'a>(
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

    pub(super) fn object_property(
        &mut self,
        property: &ObjectPropertyExpression,
    ) -> Result<(), WriteError> {
        match property {
            ObjectPropertyExpression::Named(iri) => self.entity(EntityKind::ObjectProperty, iri),
            ObjectPropertyExpression::InverseOf(iri) => {
                self.append("<ObjectInverseOf>")?;
                self.entity(EntityKind::ObjectProperty, iri)?;
                self.append("</ObjectInverseOf>")
            }
        }
    }

    pub(super) fn class_list(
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
