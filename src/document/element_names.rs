//! Element names: OWL/XML elements must be in the OWL namespace.

use quick_xml::name::{NamespaceResolver, QName, ResolveResult};

use super::frame::OWL;
use crate::Error;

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
            return Err(Error::Syntax("expected an OWL namespace element"));
        }
        self.owl_prefix = Some(prefix.into());
        Ok(local.into_inner())
    }

    /// Forget the remembered prefix after namespace bindings change.
    pub(super) fn scope_changed(&mut self) {
        self.owl_prefix = None;
    }
}
