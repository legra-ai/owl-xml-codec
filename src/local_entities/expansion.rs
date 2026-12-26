//! Bounded expansion of entity references inside entity values.

use std::collections::BTreeMap;
use std::sync::Arc;

use quick_xml::escape::resolve_predefined_entity;

use super::declarations::Declared;
use super::push_spaced;
use crate::Error;
use crate::prefix_table::NcName;

/// Deepest chain of entity references one replacement text may follow.
pub(super) const MAX_EXPANSION_DEPTH: usize = 16;

/// Total bytes of all replacement texts of one document, after expansion.
pub(super) const MAX_EXPANDED_BYTES: usize = 1024 * 1024;

/// What a reference to a declared entity gives.
#[derive(Clone)]
pub(super) enum Entity {
    Text(Replacement),
    /// The text has markup, or a reference that is not one.
    Markup,
    /// The named entity, or one that its text refers to, is external. All
    /// entities that refer to one share its name.
    External(Arc<str>),
    /// The text refers to an entity that is not declared.
    Undeclared,
}

/// The text of an entity with every reference in it resolved.
#[derive(Clone, Default)]
pub(super) struct Replacement {
    pub(super) text: String,
    /// The text for an attribute, if that is another one: there, white space
    /// becomes spaces unless a character reference gives it.
    attribute: Option<String>,
}

impl Replacement {
    pub(super) fn attribute(&self) -> &str {
        self.attribute.as_deref().unwrap_or(&self.text)
    }
}

/// Expands every declared literal value into its replacement text,
/// memoizing each entity once and bounding depth and total size.
pub(super) struct Expansion<'d> {
    declared: &'d BTreeMap<&'d str, Declared<'d>>,
    // bounded: total text bytes capped by `MAX_EXPANDED_BYTES`.
    expanded: BTreeMap<String, Entity>,
    // bounded: one entry per declared entity.
    depths: BTreeMap<&'d str, usize>,
    // bounded: at most `MAX_EXPANSION_DEPTH` names.
    active: Vec<&'d str>,
    /// The bytes of text made so far, also of a text that is given up when it
    /// turns out to refer to an entity without one.
    total: usize,
}

impl<'d> Expansion<'d> {
    pub(super) const fn new(declared: &'d BTreeMap<&'d str, Declared<'d>>) -> Self {
        Self {
            declared,
            expanded: BTreeMap::new(),
            depths: BTreeMap::new(),
            active: Vec::new(),
            total: 0,
        }
    }

    /// Every declared entity.
    pub(super) fn expand_all(mut self) -> Result<BTreeMap<String, Entity>, Error> {
        for (name, declared) in self.declared {
            self.entity(name, *declared)?;
        }
        Ok(self.expanded)
    }

    /// Expand `name` once; return the depth of its reference chain.
    fn entity(&mut self, name: &'d str, declared: Declared<'d>) -> Result<usize, Error> {
        if let Some(&depth) = self.depths.get(name) {
            return Ok(depth);
        }
        if self.active.contains(&name) {
            return Err(Error::Syntax("recursive XML entity reference"));
        }
        if self.active.len() == MAX_EXPANSION_DEPTH {
            return Err(Error::EntityDepthLimit {
                limit: MAX_EXPANSION_DEPTH,
            });
        }
        self.active.push(name);
        let (entity, nested) = match declared {
            Declared::Internal(literal) => self.replacement(&included(literal)?)?,
            Declared::External => (Entity::External(name.into()), 0),
        };
        self.active.pop();
        let depth = nested + 1;
        if depth > MAX_EXPANSION_DEPTH {
            return Err(Error::EntityDepthLimit {
                limit: MAX_EXPANSION_DEPTH,
            });
        }
        self.expanded.insert(name.to_owned(), entity);
        self.depths.insert(name, depth);
        Ok(depth)
    }

    /// Resolve the references of a replacement text; return what it gives
    /// and the deepest chain of entity references it followed.
    fn replacement(&mut self, source: &str) -> Result<(Entity, usize), Error> {
        if source.contains('<') || source.contains("]]>") {
            return Ok((Entity::Markup, 0));
        }
        let (mut text, mut attribute) = (String::new(), String::new());
        let mut depth = 0;
        let mut rest = source;
        while let Some((before, after)) = rest.split_once('&') {
            self.charge(before.len())?;
            text.push_str(before);
            push_spaced(&mut attribute, before);
            let Some((reference, tail)) = after.split_once(';') else {
                return Ok((Entity::Markup, depth));
            };
            if let Some(number) = reference.strip_prefix('#') {
                let Ok(character) = character_reference(number) else {
                    return Ok((Entity::Markup, depth));
                };
                self.charge(character.len_utf8())?;
                text.push(character);
                attribute.push(character);
            } else if let Some(predefined) = resolve_predefined_entity(reference) {
                self.charge(predefined.len())?;
                text.push_str(predefined);
                attribute.push_str(predefined);
            } else if let Some((name, declared)) = self.declared.get_key_value(reference) {
                depth = depth.max(self.entity(name, *declared)?);
                match &self.expanded[reference] {
                    Entity::Text(nested) => {
                        self.total = Self::sum(self.total, nested.text.len())?;
                        text.push_str(&nested.text);
                        attribute.push_str(nested.attribute());
                    }
                    unusable => return Ok((unusable.clone(), depth)),
                }
            } else if NcName::is_valid(reference) {
                return Ok((Entity::Undeclared, depth));
            } else {
                return Ok((Entity::Markup, depth));
            }
            rest = tail;
        }
        self.charge(rest.len())?;
        text.push_str(rest);
        push_spaced(&mut attribute, rest);
        let attribute = Some(attribute).filter(|attribute| *attribute != text);
        Ok((Entity::Text(Replacement { text, attribute }), depth))
    }

    /// Count `bytes` of text before they are made.
    fn charge(&mut self, bytes: usize) -> Result<(), Error> {
        self.total = Self::sum(self.total, bytes)?;
        Ok(())
    }

    const fn sum(total: usize, bytes: usize) -> Result<usize, Error> {
        let sum = total.saturating_add(bytes);
        if sum > MAX_EXPANDED_BYTES {
            return Err(Error::EntityExpansionLimit {
                limit: MAX_EXPANDED_BYTES,
            });
        }
        Ok(sum)
    }
}

/// The replacement text that the literal value of a declaration gives: its
/// character references are resolved, its entity references stay (XML 1.0
/// section 4.5).
fn included(literal: &str) -> Result<String, Error> {
    if literal.contains('%') {
        return Err(Error::Syntax("percent sign in an XML entity value"));
    }
    let mut text = String::with_capacity(literal.len());
    let mut rest = literal;
    while let Some((before, after)) = rest.split_once('&') {
        text.push_str(before);
        let (reference, tail) = after
            .split_once(';')
            .ok_or(Error::Syntax("unterminated XML entity reference"))?;
        if let Some(number) = reference.strip_prefix('#') {
            text.push(character_reference(number)?);
        } else if NcName::is_valid(reference) {
            text.extend(["&", reference, ";"]);
        } else {
            return Err(Error::Syntax("invalid XML entity reference"));
        }
        rest = tail;
    }
    text.push_str(rest);
    Ok(text)
}

/// The character of a reference `&#number;`.
pub(super) fn character_reference(number: &str) -> Result<char, Error> {
    if number.contains('+') {
        return Err(Error::Syntax("invalid XML character reference"));
    }
    let code = match number.strip_prefix('x') {
        Some(hex) => u32::from_str_radix(hex, 16),
        None => number.parse(),
    }
    .map_err(|_| Error::Syntax("invalid XML character reference"))?;
    char::from_u32(code)
        .filter(|&c| {
            matches!(c, '\t' | '\n' | '\r') || (c >= ' ' && !matches!(c, '\u{FFFE}' | '\u{FFFF}'))
        })
        .ok_or(Error::Syntax("invalid XML character reference"))
}
