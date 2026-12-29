//! Element names: OWL/XML elements must be in the OWL namespace.

use quick_xml::name::{NamespaceResolver, QName, ResolveResult};

use super::frame::OWL;
use crate::{ElementProblem, Error, Excerpt};

const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";

/// Resolves element names to their OWL local names, remembering the last
/// prefix found to bind the OWL namespace. Namespace bindings change only
/// when a scope opens or closes, which forgets that prefix.
#[derive(Default)]
pub(super) struct ElementNames {
    /// The raw prefix, empty for unprefixed names, last resolved to OWL.
    owl_prefix: Option<Box<str>>,
}

impl ElementNames {
    /// The local name of an element in the OWL namespace.
    pub(super) fn owl_local<'n>(
        &mut self,
        resolver: &NamespaceResolver,
        name: QName<'n>,
        is_root: bool,
    ) -> Result<&'n str, Error> {
        let raw = name.into_inner();
        let (prefix, local) = match memchr::memchr(b':', raw.as_bytes()) {
            Some(colon) => (&raw[..colon], &raw[colon + 1..]),
            None => ("", raw),
        };
        if self
            .owl_prefix
            .as_deref()
            .is_some_and(|owl| owl.len() == prefix.len())
            && (prefix.is_empty() || self.owl_prefix.as_deref() == Some(prefix))
        {
            return Ok(local);
        }
        let (namespace, local) = resolver.resolve_element(name);
        if !matches!(namespace, ResolveResult::Bound(value) if value.0 == OWL) {
            return Err(Self::foreign(&namespace, local.into_inner(), is_root).into());
        }
        self.owl_prefix = Some(prefix.into());
        Ok(local.into_inner())
    }

    /// What is wrong with an element that is not in the namespace of OWL.
    #[cold]
    fn foreign(namespace: &ResolveResult<'_>, local: &str, is_root: bool) -> ElementProblem {
        match namespace {
            ResolveResult::Bound(value) if is_root && value.0 == RDF && local == "RDF" => {
                ElementProblem::RdfXml
            }
            _ if is_root && local != "Ontology" => ElementProblem::NotOntology,
            ResolveResult::Bound(value) => ElementProblem::OtherNamespace(Excerpt::new(value.0)),
            ResolveResult::Unbound => ElementProblem::NoNamespace { is_root },
            ResolveResult::Unknown(prefix) => ElementProblem::UndeclaredPrefix {
                prefix: Excerpt::new(prefix),
            },
        }
    }

    /// Forget the remembered prefix after namespace bindings change.
    pub(super) fn scope_changed(&mut self) {
        self.owl_prefix = None;
    }
}
