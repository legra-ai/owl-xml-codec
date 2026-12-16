use std::collections::BTreeMap;

use quick_xml::escape::resolve_predefined_entity;

use crate::{
    Error,
    document::{check_text, xml_space},
    prefix_table::NcName,
};

/// The supported internal subset contains only text-only general entities.
pub(crate) struct LocalEntities {
    pub(crate) root: String,
    // bounded: declared in one DOCTYPE event, capped by the per-event input budget.
    values: BTreeMap<String, String>,
}

impl LocalEntities {
    pub(crate) fn parse(input: &str) -> Result<Self, Error> {
        check_text(input)?;
        let name_end = input
            .find(|c| xml_space(c) || c == '[')
            .unwrap_or(input.len());
        let (root, rest) = input.split_at(name_end);
        let valid_name = match root.split_once(':') {
            Some((prefix, local)) => NcName::is_valid(prefix) && NcName::is_valid(local),
            None => NcName::is_valid(root),
        };
        if !valid_name {
            return Err(Error::Syntax("invalid DOCTYPE root name"));
        }
        let mut entities = Self {
            root: root.to_owned(),
            values: BTreeMap::new(),
        };
        let rest = rest.trim_matches(xml_space);
        if rest.is_empty() {
            return Ok(entities);
        }
        let mut subset = rest
            .strip_prefix('[')
            .ok_or(Error::Unsupported("external XML subset"))?
            .strip_suffix(']')
            .ok_or(Error::Syntax("unterminated XML internal subset"))?
            .trim_start_matches(xml_space);
        while !subset.is_empty() {
            let declaration = subset
                .strip_prefix("<!ENTITY")
                .ok_or(Error::Unsupported("XML internal subset declaration"))?;
            let (name, rest) = entity_name(declaration)?;
            let quote = match rest.as_bytes().first() {
                Some(b'\'') => '\'',
                Some(b'"') => '"',
                _ => return Err(Error::Unsupported("external or unquoted XML entity")),
            };
            let (value, tail) = rest[1..]
                .split_once(quote)
                .ok_or(Error::Syntax("unterminated XML entity value"))?;
            if value.contains(['<', '&', '%']) || value.contains("]]>") {
                return Err(Error::Unsupported(
                    "XML entity replacement is not plain text",
                ));
            }
            if resolve_predefined_entity(name).is_some() {
                return Err(Error::Unsupported("predefined XML entity redeclaration"));
            }
            let value = value.replace("\r\n", "\n").replace('\r', "\n");
            if entities.values.insert(name.to_owned(), value).is_some() {
                return Err(Error::Unsupported("duplicate XML entity declaration"));
            }
            subset = tail
                .trim_start_matches(xml_space)
                .strip_prefix('>')
                .ok_or(Error::Syntax("unexpected XML entity declaration suffix"))?
                .trim_start_matches(xml_space);
        }
        Ok(entities)
    }

    pub(crate) fn get(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    /// Bound expansion before asking the tokenizer to allocate normalized values.
    pub(crate) fn attribute_bytes(&self, value: &[u8]) -> usize {
        let mut bytes = value.len();
        for reference in value.split(|&byte| byte == b'&').skip(1) {
            let Some(end) = reference.iter().position(|&byte| byte == b';') else {
                continue;
            };
            if let Ok(name) = std::str::from_utf8(&reference[..end])
                && let Some(replacement) = self.get(name)
            {
                bytes = bytes.saturating_add(replacement.len().saturating_sub(end + 2));
            }
        }
        bytes
    }
}

fn entity_name(declaration: &str) -> Result<(&str, &str), Error> {
    let trimmed = declaration.trim_start_matches(xml_space);
    if trimmed.len() == declaration.len() {
        return Err(Error::Syntax("expected whitespace before XML entity name"));
    }
    if trimmed.starts_with('%') {
        return Err(Error::Unsupported("XML parameter entity"));
    }
    let (name, rest) = trimmed
        .split_once(xml_space)
        .ok_or(Error::Syntax("expected XML entity name and value"))?;
    if !NcName::is_valid(name) {
        return Err(Error::Syntax("invalid XML entity name"));
    }
    Ok((name, rest.trim_start_matches(xml_space)))
}
