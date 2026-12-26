//! Reads the pieces of a document type declaration.

use super::xml_space;
use crate::Error;
use crate::prefix_table::NcName;

/// The part of a document type declaration that is not read yet.
pub(super) struct Cursor<'a>(&'a str);

impl<'a> Cursor<'a> {
    pub(super) const fn new(text: &'a str) -> Self {
        Self(text)
    }

    pub(super) const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Pass `token`, if it is next.
    pub(super) fn take(&mut self, token: &str) -> bool {
        let rest = self.0.strip_prefix(token);
        self.0 = rest.unwrap_or(self.0);
        rest.is_some()
    }

    /// Pass white space and tell whether there was any.
    pub(super) fn space(&mut self) -> bool {
        let rest = self.0.trim_start_matches(xml_space);
        let passed = rest.len() < self.0.len();
        self.0 = rest;
        passed
    }

    /// Pass the white space that has to be here.
    pub(super) fn separator(&mut self) -> Result<(), Error> {
        if self.space() {
            return Ok(());
        }
        Err(Error::Syntax("expected white space in the DOCTYPE"))
    }

    /// The text before the first character that `ends` accepts.
    pub(super) fn until(&mut self, ends: impl Fn(char) -> bool) -> &'a str {
        let (text, rest) = self.0.split_at(self.0.find(ends).unwrap_or(self.0.len()));
        self.0 = rest;
        text
    }

    /// The text before `delimiter`, which is passed too.
    pub(super) fn through(&mut self, delimiter: &str) -> Result<&'a str, Error> {
        let (text, rest) = self
            .0
            .split_once(delimiter)
            .ok_or(Error::Syntax("unterminated declaration in the DOCTYPE"))?;
        self.0 = rest;
        Ok(text)
    }

    /// The name of an entity, a notation or the target of an instruction,
    /// which the namespace recommendation gives no colon.
    pub(super) fn name(&mut self) -> Result<&'a str, Error> {
        let name = self.until(|c| xml_space(c) || matches!(c, ';' | '>' | '"' | '\'' | '?'));
        if !NcName::is_valid(name) {
            return Err(Error::Syntax("invalid name in the DOCTYPE"));
        }
        Ok(name)
    }

    /// The text of a literal, if one is next.
    pub(super) fn literal(&mut self) -> Result<Option<&'a str>, Error> {
        for quote in ["\"", "'"] {
            if self.take(quote) {
                return self.through(quote).map(Some);
            }
        }
        Ok(None)
    }

    /// Pass the end of a declaration.
    pub(super) fn end(&mut self) -> Result<(), Error> {
        self.space();
        if self.take(">") {
            return Ok(());
        }
        Err(Error::Syntax(
            "unexpected end of a declaration in the DOCTYPE",
        ))
    }

    /// Pass `SYSTEM "..."` or `PUBLIC "..." "..."` and tell whether there was
    /// one. What it names is never fetched.
    pub(super) fn external_id(&mut self) -> Result<bool, Error> {
        let literals = if self.take("SYSTEM") {
            1
        } else if self.take("PUBLIC") {
            2
        } else {
            return Ok(false);
        };
        for _ in 0..literals {
            self.separator()?;
            self.literal()?
                .ok_or(Error::Syntax("expected a quoted identifier in the DOCTYPE"))?;
        }
        Ok(true)
    }
}
