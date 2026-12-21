//! The reader and the writer run on a work-stealing executor: their futures
//! are `Send` whenever the source or the sink is.

use owl_xml_codec::{OntologyEvent, OwlXmlReader, OwlXmlWriter};
use tokio::io::{AsyncRead, AsyncWrite};

fn assert_send<T: Send>(_: T) {}

fn writer_futures<W: AsyncWrite + Unpin + Send>(mut writer: OwlXmlWriter<W>, event: OntologyEvent) {
    assert_send(writer.write_event(&event));
    assert_send(writer.finish());
}

fn reader_futures<R: AsyncRead + Unpin + Send>(mut reader: OwlXmlReader<R>) {
    assert_send(reader.next_event());
}

#[test]
fn reading_and_writing_are_send() {
    let _: fn(OwlXmlWriter<Vec<u8>>, OntologyEvent) = writer_futures;
    let _: fn(OwlXmlReader<&'static [u8]>) = reader_futures;
}
