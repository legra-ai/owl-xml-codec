//! The IRIs that the OWL API reads in its own way.
//!
//! OWL 2 resolves a relative IRI against `xml:base` as XML Base and RFC 3986
//! say. The OWL API, and so Protégé and ROBOT, joins the two texts instead, and
//! writes IRIs so that this gives them back.

use std::collections::BTreeMap;

use iri_rfc3987::Iri;

use super::bases::Base;

/// An IRI for which the OWL API has another reading.
#[derive(Debug)]
pub(crate) struct OtherReading {
    pub(crate) written: String,
    pub(crate) resolved: Iri<String>,
    pub(crate) owl_api: String,
}

/// Compares each IRI with what the OWL API makes of it.
#[derive(Default)]
pub(crate) struct OwlApi {
    /// The relative namespaces, as they are written, by their prefix.
    // bounded: by the limit on prefix declarations.
    namespaces: BTreeMap<String, String>,
    /// Those of the current XML event.
    // bounded: one XML event has at most two IRIs, those of the root.
    pub(crate) found: Vec<OtherReading>,
}

impl OwlApi {
    /// An IRI that the OWL API joins to the base.
    pub(super) fn joined(&mut self, written: &str, base: &Base, resolved: &Iri<String>) {
        let whole = resolved.as_str();
        // An absolute IRI is kept as it is written.
        let is_same = whole == written
            || whole
                .strip_suffix(written)
                .is_some_and(|start| start == base.written());
        if !is_same {
            let owl_api = format!("{}{written}", base.written());
            self.add(written, resolved, owl_api);
        }
    }

    /// An IRI that the OWL API keeps as it is written, also if it is relative.
    pub(super) fn kept(&mut self, written: &str, resolved: &Iri<String>) {
        if resolved.as_str() != written {
            self.add(written, resolved, written.to_owned());
        }
    }

    /// The declaration of a prefix. The OWL API keeps a relative namespace, and
    /// joins each name that has the prefix to the base.
    pub(super) fn namespace(&mut self, prefix: &str, written: &str, resolved: &Iri<String>) {
        if resolved.as_str() != written {
            self.namespaces
                .insert(prefix.to_owned(), written.to_owned());
        }
    }

    /// A name with a prefix.
    pub(super) fn name(&mut self, written: &str, base: &Base, resolved: &Iri<String>) {
        if self.namespaces.is_empty() {
            return;
        }
        let Some((prefix, local)) = written.split_once(':') else {
            return;
        };
        let Some(namespace) = self.namespaces.get(prefix) else {
            return;
        };
        let owl_api = format!("{}{namespace}{local}", base.written());
        if resolved.as_str() != owl_api {
            self.add(written, resolved, owl_api);
        }
    }

    fn add(&mut self, written: &str, resolved: &Iri<String>, owl_api: String) {
        self.found.push(OtherReading {
            written: written.to_owned(),
            resolved: resolved.clone(),
            owl_api,
        });
    }
}
