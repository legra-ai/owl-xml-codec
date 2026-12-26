//! Reads the declarations of a DOCTYPE.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use quick_xml::escape::resolve_predefined_entity;

use super::attribute_lists::{Definition, Definitions};
use super::cursor::Cursor;
use super::expansion::character_reference;
use super::{check_qualified, xml_space};
use crate::Error;

/// What a declaration says about an entity.
#[derive(Clone, Copy)]
pub(super) enum Declared<'a> {
    /// The literal value.
    Internal(&'a str),
    External,
}

/// The declarations of one DOCTYPE that a reader needs.
///
/// XML 1.0 section 5.1: a reader that does not read a parameter entity must
/// not process the entity and attribute declarations after a reference to it,
/// except in a stand-alone document, because the entity could declare the
/// same names first.
pub(super) struct Declarations<'a> {
    pub(super) root: &'a str,
    // bounded: declared in one DOCTYPE event, capped by the per-event input budget.
    pub(super) entities: BTreeMap<&'a str, Declared<'a>>,
    pub(super) attributes: Definitions<'a>,
    /// Whether an external subset or a parameter entity was not read.
    pub(super) incomplete: bool,
    /// Whether declarations no longer count.
    ignores: bool,
}

impl<'a> Declarations<'a> {
    /// Read what follows `<!DOCTYPE`, up to its `>`.
    pub(super) fn parse(text: &'a str, standalone: bool) -> Result<Self, Error> {
        let mut declarations = Self {
            root: "",
            entities: BTreeMap::new(),
            attributes: Definitions::new(),
            incomplete: false,
            ignores: false,
        };
        let mut cursor = Cursor::new(text);
        cursor.space();
        declarations.root = cursor.until(|c| xml_space(c) || c == '[');
        check_qualified(declarations.root)?;
        cursor.space();
        declarations.incomplete = cursor.external_id()?;
        cursor.space();
        if cursor.take("[") {
            declarations.subset(&mut cursor, standalone)?;
            cursor.space();
        }
        if !cursor.is_empty() {
            return Err(Error::Syntax("unexpected text in the DOCTYPE"));
        }
        Ok(declarations)
    }

    fn subset(&mut self, cursor: &mut Cursor<'a>, standalone: bool) -> Result<(), Error> {
        loop {
            cursor.space();
            if cursor.take("]") {
                return Ok(());
            } else if cursor.take("<!--") {
                cursor.through("--")?;
                if !cursor.take(">") {
                    return Err(Error::Syntax("invalid comment in the DOCTYPE"));
                }
            } else if cursor.take("<?") {
                if cursor.name()?.eq_ignore_ascii_case("xml") {
                    return Err(Error::Syntax("misplaced XML declaration"));
                }
                cursor.through("?>")?;
            } else if cursor.take("%") {
                cursor.name()?;
                if !cursor.take(";") {
                    return Err(Error::Syntax("invalid parameter entity reference"));
                }
                self.incomplete = true;
                self.ignores = !standalone;
            } else if cursor.take("<!ENTITY") {
                self.entity(cursor)?;
            } else if cursor.take("<!ATTLIST") {
                self.attribute_list(cursor)?;
            } else if cursor.take("<!ELEMENT") {
                cursor.separator()?;
                if cursor.through(">")?.contains(['<', '%', '"', '\'']) {
                    return Err(Error::Syntax("invalid XML element declaration"));
                }
            } else if cursor.take("<!NOTATION") {
                Self::notation(cursor)?;
            } else {
                return Err(Error::Syntax("unexpected text in the XML internal subset"));
            }
        }
    }

    fn notation(cursor: &mut Cursor<'a>) -> Result<(), Error> {
        cursor.separator()?;
        cursor.name()?;
        cursor.separator()?;
        // A notation may have a public identifier alone.
        let public = cursor.take("PUBLIC");
        if public {
            cursor.separator()?;
            cursor
                .literal()?
                .ok_or(Error::Syntax("expected a quoted identifier in the DOCTYPE"))?;
            cursor.space();
            cursor.literal()?;
        } else if !cursor.external_id()? {
            return Err(Error::Syntax("invalid XML notation declaration"));
        }
        cursor.end()
    }

    fn entity(&mut self, cursor: &mut Cursor<'a>) -> Result<(), Error> {
        cursor.separator()?;
        let parameter = cursor.take("%");
        if parameter {
            cursor.separator()?;
        }
        let name = cursor.name()?;
        cursor.separator()?;
        let declared = match cursor.literal()? {
            Some(value) => Declared::Internal(value),
            None if cursor.external_id()? => {
                if cursor.space() && !parameter && cursor.take("NDATA") {
                    cursor.separator()?;
                    cursor.name()?;
                }
                Declared::External
            }
            None => return Err(Error::Syntax("unquoted XML entity value")),
        };
        cursor.end()?;
        if parameter {
            return Ok(());
        }
        if let Some(predefined) = resolve_predefined_entity(name) {
            return declared.check_predefined(predefined);
        }
        if !self.ignores {
            // XML 1.0 section 4.2: the first declaration counts.
            self.entities.entry(name).or_insert(declared);
        }
        Ok(())
    }

    fn attribute_list(&mut self, cursor: &mut Cursor<'a>) -> Result<(), Error> {
        cursor.separator()?;
        let element = cursor.until(|c| xml_space(c) || c == '>');
        check_qualified(element)?;
        loop {
            let separated = cursor.space();
            if cursor.take(">") {
                return Ok(());
            }
            if !separated {
                return Err(Error::Syntax("expected white space in the DOCTYPE"));
            }
            let name = cursor.until(xml_space);
            check_qualified(name)?;
            cursor.separator()?;
            let definition = Definition::parse(cursor)?;
            if self.ignores {
                if definition.has_effect() {
                    return Err(Error::Unsupported(
                        "attribute declaration after a parameter entity, which is never read",
                    ));
                }
                continue;
            }
            if let Some(value) = definition.default {
                self.check_default(value)?;
            }
            // XML 1.0 section 3.3: the first definition counts.
            if let Entry::Vacant(entry) = self.attributes.entry(element).or_default().entry(name) {
                entry.insert(definition);
            }
        }
    }

    const fn undeclared_default(&self) -> Error {
        if self.incomplete {
            Error::ExternalSubset
        } else {
            Error::Syntax("undeclared XML entity in an attribute default")
        }
    }

    /// Check that a default value refers only to entities declared before it.
    fn check_default(&self, value: &str) -> Result<(), Error> {
        if value.contains('<') {
            return Err(Error::Syntax("markup in an attribute default"));
        }
        for reference in value.split('&').skip(1) {
            let (name, _) = reference
                .split_once(';')
                .ok_or(Error::Syntax("unterminated XML entity reference"))?;
            if !name.starts_with('#')
                && resolve_predefined_entity(name).is_none()
                && !self.entities.contains_key(name)
            {
                return Err(self.undeclared_default());
            }
        }
        Ok(())
    }
}

impl Declared<'_> {
    /// Check that this declares the character of a predefined entity, as XML
    /// 1.0 section 4.6 allows: `<` and `&` need the reference to a reference.
    fn check_predefined(self, character: &str) -> Result<(), Error> {
        let refers = |text: &str| {
            text.strip_prefix("&#")
                .and_then(|rest| rest.strip_suffix(';'))
                .and_then(|number| character_reference(number).ok())
                .is_some_and(|c| character.contains(c))
        };
        let valid = match self {
            Self::External => false,
            Self::Internal(value) => {
                let escaped = value
                    .strip_prefix("&#38;")
                    .or_else(|| value.strip_prefix("&#x26;"))
                    .is_some_and(|rest| refers(&format!("&{rest}")));
                let plain = !matches!(character, "<" | "&");
                escaped || (plain && (value == character || refers(value)))
            }
        };
        if valid {
            Ok(())
        } else {
            Err(Error::Syntax("another value for a predefined XML entity"))
        }
    }
}
