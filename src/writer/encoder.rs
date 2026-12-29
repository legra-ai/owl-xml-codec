//! Per-event encoder: escaping, IRIs, annotations, individuals and literals.

use iri_namespace::IriPlace;
use iri_rfc3987::Iri;
use owl_structural_model::{
    Annotation, AnnotationValue, BlankNodeId, ClassExpression, EntityKind, Individual,
    ObjectPropertyExpression, OwlLiteral,
};
use rdf_structural_model::RDF_PLAIN_LITERAL;

use super::{
    limits::WriteError, node_id::NodeId, prefixes::WriterPrefixes,
    xml_character_check::XmlCharacterCheck,
};
use crate::document::check_text;

const XSD_STRING: &str = "http://www.w3.org/2001/XMLSchema#string";

pub(super) struct Encoder<'p> {
    // bounded: one encoded event, capped by `WriteLimits::event_bytes`.
    pub(super) bytes: Vec<u8>,
    pub(super) limit: usize,
    pub(super) max_depth: usize,
    pub(super) reserved: usize,
    /// Comes before every line of its own.
    pub(super) margin: &'static str,
    pub(super) blank_scope: Option<Iri<String>>,
    pub(super) prefixes: &'p mut WriterPrefixes,
    pub(super) characters: &'p mut XmlCharacterCheck,
    /// Leaves out the datatype of an `xsd:string`.
    pub(super) has_plain_strings: bool,
    /// Those it was left out for in this event.
    pub(super) plain_strings: u64,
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
        // Copy each run without markup characters in one piece and append
        // the references between runs: no expanded temporary is allocated.
        let mut rest = text;
        while let Some(at) = rest.find(['&', '<', '>', '"', '\'']) {
            self.append(&rest[..at])?;
            self.append(match rest.as_bytes()[at] {
                b'&' => "&amp;",
                b'<' => "&lt;",
                b'>' => "&gt;",
                b'"' => "&quot;",
                _ => "&apos;",
            })?;
            rest = &rest[at + 1..];
        }
        self.append(rest)
    }

    /// Append `open`, the prefixed name of `iri` and `close`, or nothing when
    /// `iri` has no prefixed name.
    fn abbreviated(
        &mut self,
        [open, close]: [&str; 2],
        iri: &Iri<String>,
        place: IriPlace,
    ) -> Result<bool, WriteError> {
        let start = self.bytes.len();
        self.bytes.extend_from_slice(open.as_bytes());
        if !self.prefixes.append_name(iri, place, &mut self.bytes) {
            self.bytes.truncate(start);
            return Ok(false);
        }
        if self.bytes.len() > self.limit - self.reserved {
            return Err(WriteError::EventLimit { limit: self.limit });
        }
        self.append(close)?;
        Ok(true)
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
        self.characters.check(value)?;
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
        let place = match kind {
            EntityKind::Datatype => IriPlace::Datatype,
            EntityKind::ObjectProperty
            | EntityKind::DataProperty
            | EntityKind::AnnotationProperty => IriPlace::Predicate,
            EntityKind::Class | EntityKind::NamedIndividual => IriPlace::Object,
        };
        if !self.abbreviated([" abbreviatedIRI=\"", "\""], iri, place)? {
            self.iri_attribute("IRI", iri)?;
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
        if depth > self.max_depth {
            return Err(WriteError::Unsupported("annotation depth limit"));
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
        let tags = ["<AbbreviatedIRI>", "</AbbreviatedIRI>"];
        if self.abbreviated(tags, value, IriPlace::Object)? {
            return Ok(());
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
        let scope = self
            .blank_scope
            .get_or_insert_with(|| value.scope().clone());
        let node_id = NodeId::new(value, scope);
        self.append("<AnonymousIndividual nodeID=\"")?;
        self.check_size(node_id.len())?;
        node_id.write_to(&mut self.bytes);
        self.append("\"/>")
    }

    pub(super) fn literal(&mut self, v: &OwlLiteral) -> Result<(), WriteError> {
        // OWL 2 has other ways to write what such a literal says.
        let plain;
        let v = if v.metadata().datatype().as_str() == RDF_PLAIN_LITERAL {
            plain = OwlLiteral::from_plain_literal(v.lexical());
            &plain
        } else {
            v
        };
        check_text(v.lexical()).map_err(|_| WriteError::Unsupported("XML character"))?;
        self.append("<Literal")?;
        match v.metadata().facets() {
            rdf_structural_model::LiteralFacets::None
                if self.has_plain_strings && v.metadata().datatype().as_str() == XSD_STRING =>
            {
                self.plain_strings += 1;
            }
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
