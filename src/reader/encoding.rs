//! What the document says about its encoding, and what it is read in.

use tokio::io::AsyncRead;
use xml_input::CharacterEncoding;

use super::OwlXmlReader;

impl<R: AsyncRead + Unpin> OwlXmlReader<R> {
    /// The encoding in which the document is read, whatever its XML
    /// declaration says: [`CharacterEncoding::UTF_8`] with
    /// [`OwlXmlReader::from_text`].
    ///
    /// `None` until it is known. From the first event on it is. UTF-16 has its
    /// byte order: `UTF-16BE` or `UTF-16LE`, never `UTF-16`.
    ///
    /// After an error it is what was known by then. That is `None` for an
    /// unknown name in the XML declaration, unless a byte order mark, the
    /// first bytes of UTF-16 or the caller told the encoding.
    pub fn encoding(&self) -> Option<CharacterEncoding> {
        self.source.get_ref().source().encoding()
    }

    /// The encoding that the XML declaration names, as it is written.
    ///
    /// It is also given where it does not count: with
    /// [`OwlXmlReader::from_text`], [`Config::with_encoding`](crate::Config::with_encoding) or a byte order
    /// mark. The name may be unknown or wrong; if the document is refused for
    /// it, it is still given after the error.
    ///
    /// `None` until the declaration has been read, and in a document without
    /// one or without a name in it. As in XML, only what starts the document
    /// is its declaration.
    pub fn declared_encoding(&self) -> Option<&str> {
        self.declared_encoding
            .as_deref()
            .or_else(|| self.source.get_ref().source().refused_name())
    }
}
