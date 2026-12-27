//! How a document gets to the reader: as its bytes, or as decoded text.

use tokio::io::AsyncRead;

use crate::{CharacterEncoding, Config, OwlXmlReader, ReaderBuffers};

impl<R: AsyncRead + Unpin> OwlXmlReader<R> {
    /// Read the bytes of a document as they were stored or sent.
    ///
    /// Do not pass the bytes of text that is already decoded: its XML
    /// declaration still names the old encoding, so the reader decodes it a
    /// second time and gives wrong characters without an error. With
    /// `encoding="ISO-8859-1"`, `é` becomes `Ã©`. Use [`Self::from_text`]
    /// for a `&str`, and for a stream of decoded text
    /// [`Config::with_encoding`] with [`CharacterEncoding::UTF_8`].
    pub fn new(source: R, config: Config) -> Self {
        Self::with_buffers(source, config, ReaderBuffers::new())
    }
}

impl<'a> OwlXmlReader<&'a [u8]> {
    /// Read a document that is already decoded, such as a `String`.
    ///
    /// The text is read as what it is, whatever encoding its XML declaration
    /// or [`Config::with_encoding`] names. A byte order mark at its start is
    /// passed. Positions count the bytes of `text`.
    pub fn from_text(text: &'a str, config: Config) -> Self {
        Self::new(
            text.as_bytes(),
            config.with_encoding(CharacterEncoding::UTF_8),
        )
    }
}
