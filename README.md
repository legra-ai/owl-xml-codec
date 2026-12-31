# owl-xml-codec

Rust reader and writer for a subset of OWL/XML.

`OwlXmlReader` streams an XML 1.0 subset in any usual [encoding](#encodings) over Tokio and yields one
`OntologyEvent` per `next_event().await`. It emits ontology
identity, prefix declarations, import IRIs, all six entity declaration kinds,
and named-class `SubClassOf`, `EquivalentClasses`, `DisjointClasses`, and
`DisjointUnion` axioms. The seven unary
object-property characteristic axioms accept named properties and
`ObjectInverseOf` expressions. `SubObjectPropertyOf` and
`InverseObjectProperties` support those same operands. The equivalent and
disjoint object-property axioms preserve operand order and repetitions
within the existing axiom-node limit. `HasKey` supports the codec's class
expressions, followed by named or inverse object properties and named data
properties in OWL/XML order. At least one property is required, and the
existing axiom-node limit bounds the complete key. `SubObjectPropertyOf` also accepts ordered
`ObjectPropertyChain` operands with named or inverse members. Reading a chain
has a limit on its members, configurable with
`with_property_chain_limit`. The two object property domain and range
axioms accept a named or inverse property and a named class.
Class, object-property, and data-property assertions accept named and scoped
anonymous individuals. The same individual syntax works in `SameIndividual`,
`DifferentIndividuals`, `ObjectOneOf`, and `ObjectHasValue`. Set the reader's
document scope with `Config::with_blank_node_scope` before reading anonymous
individuals. The writer takes the scope of a document's first anonymous individual as
its own: an NCName label of that scope is written as is unless it has the shape of an
encoding (`b` followed only by `0-9a-f_`); any other label becomes `b` + hex(label), and
a label of another scope `b` + hex(scope) + `_` + hex(label). The reader also takes the
two forms that the OWL API writes: a `nodeID` that starts with `_:`, which is not part of
the label, and an abbreviated IRI that is a prefix alone, such as `dc:`. IRIs follow inherited
`xml:base`, and abbreviated IRIs expand through that document's declarations.
Prefix names and abbreviated local parts follow the OWL 2 grammar (SPARQL 1.0
`PN_PREFIX` and `PN_LOCAL`, no escapes), implemented by the
[`iri-namespace`](https://crates.io/crates/iri-namespace) `PrefixMap` with
`NameSyntax::OwlXml`. Prefix names are typed `PrefixLabel`s; a repeated or
invalid declaration fails with a typed `PrefixDeclarationError`.
Imports are delivered to the caller for resolution. Annotation assertions and
annotation-property hierarchy, domain, and range axioms preserve their typed
operands and leading axiom annotations. Anonymous annotation subjects and
values use the caller-provided document scope.

Everything the reader keeps of a document has a limit, listed under
[Untrusted input](#untrusted-input). The reader reads
XML only while the caller pulls, with one input buffer of source read-ahead, 8 KiB by default (see [Memory](#memory)).
After an error it yields `Error::Failed`, and `OwlXmlReader::error_position`
tells the byte offset and line of the XML event at which reading failed.
`event_position` tells them for the start tag of the last event, for a message about an
axiom that could be read. Use a transactional consumer if a
later parse error must roll back previously pulled events. Dropping a pending
`next_event` future can discard input the tokenizer already consumed, which a
partially read XML event cannot recover; the next call then returns
`Error::Interrupted` rather than continuing silently, and later calls return
`Error::Failed`.

```rust
use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use owl_xml_codec::{Config, Error, OwlXmlReader};
use tokio::io::AsyncRead;

async fn print_events(source: impl AsyncRead + Unpin) -> Result<(), Error> {
    let config = Config::new(
        Iri::parse_owned("https://example.org/".to_owned()).unwrap(),
        NonZeroUsize::new(64 * 1024 * 1024).unwrap(),
    );
    let mut reader = OwlXmlReader::new(source, config);
    while let Some(event) = reader.next_event().await? {
        println!("{event:?}");
    }
    Ok(())
}
```

Ontology annotations are emitted as `OntologyEvent::OntologyAnnotation`
between imports and axioms. They use the same nested annotation, scope, and
size limits as axiom annotations. Unlisted productions remain outside the reader slice. Unsupported input produces a
typed error, [with what is wrong and what is expected](#errors). `Error::UnsupportedElement` has the name of the element, at most 64 bytes of it: a rule
of SWRL, which Protégé can add, is a `DLSafeRule`. The [pinned W3C OWL 2 Primer example](tests/w3c/SOURCE.md) round-trips all
113 axioms directly, including its two local namespace entities. Namespace declarations
are normalized before comparing names or applying scope. Full conformance suite
qualification remains open.

`OwlXmlWriter` writes the same ontology event subset. It emits UTF-8 with the
OWL namespace, escapes XML values, and writes absolute IRIs. An entity or
annotation IRI under a declared prefix is written as `abbreviatedIRI` or
`<AbbreviatedIRI>`; one without a valid prefixed name falls back to `IRI` or
`<IRI>`. An absolute IRI is written and read as it is, also when it has dot
segments. The writer preserves source order and repeated class list operands. It bounds each encoded
event and the prefix declarations retained for abbreviation. Each write
awaits the Tokio sink, and `finish` closes the document and flushes the sink.
Invalid events fail before writing. Sink failures and cancelled writes stop
the writer and can leave a partial event.

## Relative IRIs

A relative IRI resolves against the nearest `xml:base`, else against the base
that `Config::new` gets. When that base is not known, use
`Config::without_base`. A relative IRI is then refused with
`Error::RelativeIri`, which has the IRI, unless the document sets `xml:base`
around it.

### The OWL API reads some of them differently

The OWL API, and so Protégé and ROBOT, does not resolve a relative IRI. It joins
the text of the base and that of the IRI, and it writes files that way. Often the
result is the same, and sometimes it is another entity:

| `xml:base` | `IRI` | By the W3C recommendation | OWL API |
| --- | --- | --- | --- |
| `http://example.com/shop` | `#Teapot` | `http://example.com/shop#Teapot` | the same |
| `http://example.com/shop/` | `Teapot` | `http://example.com/shop/Teapot` | the same |
| `http://example.com/shop` | `/Teapot` | `http://example.com/Teapot` | `http://example.com/shop/Teapot` |
| `http://example.com/shop#` | `Teapot` | `http://example.com/Teapot` | `http://example.com/shop#Teapot` |

**Which one to use.** Take `RelativeIris::OwlApi` for a document that the OWL API wrote: Protégé,
ROBOT and others write a comment with `Generated by the OWL API` below the ontology. The events then
have what these programs read. For all other documents, keep the default, `RelativeIris::W3c`.

```rust
use owl_xml_codec::{OwlXmlReader, RelativeIris};
use tokio::io::AsyncRead;

fn written_by_protege<R: AsyncRead + Unpin>(reader: OwlXmlReader<R>) -> OwlXmlReader<R> {
    reader.with_relative_iris(RelativeIris::OwlApi)
}
```

With `OwlApi`, the reader refuses a relative IRI for which there is no clear answer. It never takes
the other reading instead:

| Error | When |
| --- | --- |
| `Error::InvalidOwlApiIri` | The OWL API gets no valid absolute IRI, such as `http://example.com/shop##Teapot`, or a relative `ontologyIRI` |
| `Error::TwoBases` | There are relative IRIs under two different `xml:base`s. The OWL API remembers what it made of each text, and reads the same text under another base as before |
| `Error::EntityBase` | An element for an entity, such as `Class`, has a relative IRI and its own `xml:base`. The OWL API cannot read that |

A program that has to know about both readings asks for them, and decides whether to go on:

```rust
use std::ops::ControlFlow;

use owl_xml_codec::OwlXmlReader;
use tokio::io::AsyncRead;

/// Refuse a document that means something else to the OWL API.
fn strict<R: AsyncRead + Unpin>(reader: OwlXmlReader<R>) -> OwlXmlReader<R> {
    reader.with_owl_api_readings(|readings| {
        eprintln!("line {}: {readings}", readings.position.line());
        ControlFlow::Break(())
    })
}
```

Reading then fails with `Error::IriReadings`, which has both IRIs. The way out for
the author is to open the document in the program that wrote it, and to save it in
a format with full IRIs, such as functional syntax or RDF/XML.

This is for the IRIs of entities, annotation values, datatypes and imports. The
OWL API keeps a relative `ontologyIRI`, `versionIRI` or `facet` as it is written,
and joins a name with a relative `Prefix` to the base, so those are reported too.
Versions 4.5.29, 5.1.20 and 5.5.1 do the same; the [test data](tests/owl_api/SOURCE.md)
has what they read.

With `RelativeIris::W3c`, one case is not reported: the same relative IRI under two different
`xml:base`s, where the OWL API reads the second one as the first.

## Untrusted input

A document can come from anyone. Whatever it holds, reading it ends in events
or in a typed error, within these limits. Each is checked before the reader
keeps more.

| What the document can grow | Limit | Error |
| --- | --- | --- |
| The document | `Config::new` | `InputLimit` |
| One XML event: a tag, text, comment, DOCTYPE | `with_state_limits`, 1 MiB by default | `EventLimit` |
| The text of one element, over all its events | the event limit | `TextLimit` |
| An `xml:base`, resolved against the outer ones | the event limit | `BaseLimit` |
| Prefix declarations | `with_state_limits`, 1024 by default | `PrefixDeclarationError::Limit` |
| Namespace declarations in scope | as many as prefix declarations, and never less than 128 | `Xml` |
| Open elements | `with_structure_limits`, 64 by default and at most `Config::MAX_DEPTH`, 256 | `DepthLimit` |
| Structural nodes of one axiom | `with_structure_limits`, 262,144 by default | `AxiomNodeLimit` |
| Classes in one list | `with_class_operand_limit`, 262,144 by default | `ClassOperandLimit` |
| Members of a property chain | `with_property_chain_limit`, 262,144 by default | `PropertyChainLimit` |
| Individuals in one list | `with_individual_operand_limit`, 262,144 by default | `IndividualOperandLimit` |
| Text of one axiom: IRIs, literals, anonymous individuals | `with_axiom_text_limit`, 64 MiB by default | `AxiomTextLimit` |
| Comments that are kept | `OwlXmlReader::with_comments` | `CommentLimit` |
| Such text of the whole document | 256 times the bytes read so far, and never less than 16 MiB | `ExpansionLimit` |

The defaults take the axioms of large ontologies. A server that reads many
documents of unknown senders at once should set lower ones.

The last two stop documents in which a few bytes stand for many: a short
name for a long namespace or base, a reference for a long entity, or an element
for the long defaults of its attributes. Entities that refer to others may do so
16 deep (`EntityDepthLimit`), and the text of all entities, and that of all
attribute defaults, may take 1 MiB (`EntityExpansionLimit`).

## Encodings

> **Text that is already decoded.** `OwlXmlReader::new` takes the bytes of the
> document as they were stored or sent. For a `String` or `&str`, use
> `OwlXmlReader::from_text(text, config)`; for a stream of decoded text, use
> `config.with_encoding(CharacterEncoding::UTF_8)`. The XML declaration of such
> text still names the old encoding. `OwlXmlReader::new(text.as_bytes(), config)`
> would decode it a second time and give wrong characters without an error: with
> `encoding="ISO-8859-1"`, `é` becomes `Ã©`.

The encoding is the one of the byte order mark, else the one that the caller
gives, else the one that the XML declaration names, else UTF-8
([RFC 7303](https://www.rfc-editor.org/rfc/rfc7303#section-3)). For the `charset`
of an HTTP `Content-Type`:

```rust
use owl_xml_codec::{CharacterEncoding, Config, EncodingError};

fn with_charset(config: Config, charset: &str) -> Result<Config, EncodingError> {
    // An unknown name is refused here, before the document is read.
    let encoding: CharacterEncoding = charset.parse()?;
    Ok(config.with_encoding(encoding))
}
```

| Name | What the reader does |
|---|---|
| `UTF-8` | reads the bytes in place, without a copy |
| `UTF-16`, `UTF-16LE`, `UTF-16BE` | needs a byte order mark, an XML declaration that names it, or the caller's word |
| `US-ASCII` | refuses every other byte |
| `ISO-8859-1` | reads the real one, as XML and IANA define it: the bytes 80 to 9F are control characters, not the quotes and dashes of `windows-1252` |
| `windows-1252`, the other parts of ISO-8859, `GB18030`, `Shift_JIS` and all else that [`xml-input`](https://crates.io/crates/xml-input) lists | reads it |
| `ISO-2022-JP`, UTF-32, UTF-7, EBCDIC and unknown names | refuses the document (`EncodingError::Unsupported`) |

A name in the XML declaration that the byte order mark or the first bytes
contradict is `EncodingError::Contradiction`, unless the caller gave the
encoding: then the name is not looked at. Bytes that are wrong in the encoding are
`EncodingError::Malformed`, with the place of the first one.

After reading, and also after an error, `OwlXmlReader::encoding` tells the
encoding in which the document was read, and `OwlXmlReader::declared_encoding`
the name in its XML declaration, also where that did not count. A program that
writes the document again in UTF-8 can warn with them: an editor that has the
file open in another encoding may save it in that one, and then the new
declaration is wrong.

```rust
use owl_xml_codec::{CharacterEncoding, OwlXmlReader};
use tokio::io::AsyncRead;

fn warning(reader: &OwlXmlReader<impl AsyncRead + Unpin>) -> Option<String> {
    // Also for text that an editor passed on, which is read as UTF-8.
    if let Some(name) = reader.declared_encoding()
        && name.parse::<CharacterEncoding>() != Ok(CharacterEncoding::UTF_8)
    {
        return Some(format!("The file said it is in {name}; save it as UTF-8."));
    }
    let encoding = reader.encoding()?;
    (encoding != CharacterEncoding::UTF_8)
        .then(|| format!("The file was in {encoding}; save it as UTF-8."))
}
```

The document is decoded as it is read, in the input buffer. Besides that, the
reader keeps what its first read had after the XML declaration until it is
decoded, at most one input buffer. All limits count the text
in UTF-8, apart from that of the document, which counts the bytes of the source. So do the byte
offsets of positions. They are exact, except in GB2312, GBK, GB18030 and EUC-JP:
there every character outside ASCII counts as two bytes, or four beyond U+FFFF, so
the offset is off after one of the rare characters with another length. The place
in `EncodingError::Malformed` and all line numbers are always exact.

## Document types

A `<!DOCTYPE>` may declare the entities that OWL/XML files often use for
their namespaces. Nothing external is ever fetched. The declarations count as
XML 1.0 says:

| In the DOCTYPE | What the reader does |
| --- | --- |
| Entity with text | expands it, with the references in it; the first declaration of a name counts |
| Entity with markup in its text | refuses a reference to it |
| External entity | refuses a reference to it (`Error::ExternalEntity`) |
| External DTD (`SYSTEM`, `PUBLIC`) | does not read it, so its attribute defaults are not applied; a reference to an entity that the document does not declare itself is `Error::ExternalSubset` |
| Parameter entity | does not read it; entity declarations after a reference to it (`%x;`) do not count, unless the document is `standalone="yes"`, and a default or a type of an attribute after it is refused |
| `<!ATTLIST>` | adds the defaults to the elements, and normalizes the spaces of attributes that are not `CDATA` |
| `<!ELEMENT>`, `<!NOTATION>`, comments, processing instructions | passes them; it does not validate |

## Errors

An error says which element is wrong, what it found, and what can stand there:

```text
<NamedIndividual>: "#Cerebral Palsy" is not an IRI; write a space as %20
<EquivalentClasses>: it needs at least 2 class expressions, and has 1
<Ontology>: it has no namespace; add xmlns="http://www.w3.org/2002/07/owl#"
the prefix name "xsd:" has a colon at its end; write name="xsd"
```

`Error::Element` has an `ElementError`: the name of the element, and an `ElementProblem` with the
values in it. A program can match on those, for example to offer a repair. A repair is in the text only
where there is no doubt about it. `OwlXmlReader::error_position` tells the line.

A document can have very long values. `Excerpt` keeps at most 120 bytes of one, around the character
that is wrong. It shows characters that nobody sees as codes, such as `<U+200B>`. `Error::RelativeIri` and `IriReadings` have the whole IRIs. Of one with more than
160 characters, their messages have the first 100 and the last 60, with `…` between them.

`UnsupportedAttribute`, `Error::EntityBetweenElements` and `Error::Unsupported` are about documents that
can be valid, but that the reader does not support. One of them is `xml:lang` on another element than a
`Literal`: XML hands it down to the texts within, and the reader does not.

## Comments

Comments and processing instructions are not part of an ontology.
`OwlXmlReader::comments` and `OwlXmlReader::instructions` tell how many the
reader has passed and where the first one is, so that a program can warn before
it writes a document without them. `OwlXmlReader::doctype_comments` tells the same
of the comments in a DOCTYPE, which are never kept.

`OwlXmlReader::with_comments` keeps the comments, and `take_comments` hands over
each one with its `CommentPlace`: at the top of the document, above an event,
within it, beside it at the end of its line, or below the ontology. Events have
numbers, so a comment can go along when a program changes the order of the
axioms. `Comment::is_detached` tells whether an empty line follows. An event is
still returned as soon as its bytes have arrived, so a comment beside it comes
with the next event.

```rust
use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use owl_xml_codec::{CommentPlace, Config, Error, EventNumber, OwlXmlReader};

async fn comments() -> Result<(), Error> {
    let document = r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#">
    <!-- People. -->
    <Declaration><Class IRI="urn:Person"/></Declaration> <!-- new -->
</Ontology>"#;
    let size = |bytes| NonZeroUsize::new(bytes).expect("not zero");
    let base = Iri::parse_owned("urn:document".to_owned()).expect("an IRI");
    let config = Config::new(base, size(1 << 20));
    let mut reader =
        OwlXmlReader::new(document.as_bytes(), config).with_comments(size(1 << 20));
    let mut places = Vec::new();
    loop {
        let event = reader.next_event().await?;
        for (place, comment) in reader.take_comments() {
            places.push((place, comment.text().to_owned()));
        }
        if event.is_none() {
            break;
        }
    }
    let person = EventNumber::new(1);
    assert_eq!(
        places,
        [
            (CommentPlace::Above(person), " People. ".to_owned()),
            (CommentPlace::Beside(person), " new ".to_owned()),
        ]
    );
    Ok(())
}
```

`OwlXmlWriter::write_commented` writes an event with the comments above and
beside it, and `write_comments` those of the document, before its first event
and after its last. They come back with the same text and place. Only a comment
within an event goes above it, because the place does not tell at which operand
it stood.

XML allows no two hyphens in a row in a comment, no hyphen at its end and few
control characters. Such a comment is refused with `WriteError::Comment`, which
has its position. Nothing is written then, so the program can write the event
again without that comment, and tell that it is lost. The comments between the
last member and the end tag also go to `write_comments`, before `finish`.

`write_empty_line` sets apart groups of axioms. It writes nothing where an empty
line is already, so a program can ask for one before every group.

## Plain text

The writer gives every literal its type, also `xsd:string`. The OWL API, and so
Protégé and ROBOT, leaves that one out, and `OwlXmlWriter::with_plain_strings` does
the same:

```xml
<Literal datatypeIRI="http://www.w3.org/2001/XMLSchema#string">teapot</Literal>
<Literal>teapot</Literal>
```

This is a choice, because the recommendations do not say that both are the same. The
OWL/XML recommendation says nothing about a `Literal` without `datatypeIRI`, and its
schema only makes the attribute optional. The structural specification has literals without a
type and a language too, and there `"teapot"` stands for `"teapot@"^^rdf:PlainLiteral`: the
same text, but structurally another literal. In RDF 1.1 both are an `xsd:string`.
This reader and version 5 of the OWL API read both as `xsd:string`; version 4.5
keeps them apart. `OwlXmlWriter::plain_strings` tells how many literals were written
without their type.

## `rdf:PlainLiteral`

Versions of the OWL API before 4.5 write a text like this, with or without a language:

```xml
<Literal datatypeIRI="http://www.w3.org/1999/02/22-rdf-syntax-ns#PlainLiteral">teapot</Literal>
<Literal xml:lang="en" datatypeIRI="http://www.w3.org/1999/02/22-rdf-syntax-ns#PlainLiteral">teapot</Literal>
```

The reader gives `"teapot"` and `"teapot"@en`, the same as without the datatype, and the
writer never writes this datatype for a literal. So `"teapot"` is one literal, however it was
written. The datatype itself, such as the range of a property, stays.

| `datatypeIRI` | `xml:lang` | Text | Literal |
| --- | --- | --- | --- |
| `rdf:PlainLiteral` | `en` | `teapot` | `"teapot"@en` |
| `rdf:PlainLiteral` | none | `teapot` | `"teapot"` |
| `rdf:PlainLiteral` | none | `jane.doe@example.com` | `"jane.doe@example.com"` |
| `rdf:PlainLiteral` | none | `pl@fr` or `teapot@` | `Error::PlainLiteral` |
| `rdf:PlainLiteral` | empty | any | the text, without a language |
| `rdf:langString` | `en` | `teapot` | `"teapot"@en` |
| any other | `en` | any | an error |

`pl@fr` is an error because it has two readings. By the
[specification of the datatype](https://www.w3.org/TR/rdf-plain-literal/#Definition_of_the_rdf:PlainLiteral_Datatype)
it is the text `pl` in French; from the OWL API it is all text. Give such a literal an
`xml:lang`, also an empty one, or another datatype.

By that specification each text of this datatype has an `@`, and a language tag or nothing
after the last one. So `teapot` and the address are not valid; the reader accepts them because
programs write them. The OWL/XML recommendation says nothing about a `Literal` with
`xml:lang` and without `datatypeIRI`, or with both. Its schema
([§3.4](https://www.w3.org/TR/owl2-xml-serialization/#The_XML_Schema)) allows all of these, and
its elements mirror the structural specification, where `"teapot"@en` stands for
`"teapot@en"^^rdf:PlainLiteral`
([§5.7](https://www.w3.org/TR/owl2-syntax/#Literals)).
An empty `xml:lang` means that there is no language, as in
[XML](https://www.w3.org/TR/xml/#sec-lang-tag).

## Restrictions that name everything

A cardinality of `owl:Thing` or `rdfs:Literal` is written without that last operand:

```xml
<ObjectMinCardinality cardinality="1"><ObjectProperty IRI="#hasPart"/></ObjectMinCardinality>
```

OWL 2 says that a missing operand means just that, so both forms are the same axiom and give
the same event. A document with an explicit `owl:Thing` there loses it when it is read and
written again. The OWL API leaves it out too.

## Long axioms

The writer puts each axiom on one line, at the left edge.
`OwlXmlWriter::with_line_width` indents everything in the ontology, and opens an
axiom, or an annotation of the ontology, that is longer than so many characters.
The rules are fixed, and made so that a small change in an axiom changes few
lines:

1. An element that fits on its line stays on it. The limit counts characters as
   they are written, not bytes, and the indentation too. A comment beside the
   axiom does not count.
2. Otherwise each element in it has a line of its own, indented by four spaces
   more, and so has the end tag.
3. The same goes for each of those elements. Whether one fits depends only on its
   own text and its indentation, not on its neighbours.
4. An inverse property stays whole, and so does a facet with its value.
5. The text of a literal or an IRI is never changed, because white space counts
   there. If a literal has a line break, what it stands in does not fit.

Prefixes and imports stay on one line. Comments are indented like what they are
at, and lose that indentation when they are read.

A nested axiom with a limit of 120 characters. Another operand adds one line,
wherever it goes. The `ObjectUnionOf` fits, so it stays whole:

```xml
    <SubClassOf>
        <Class abbreviatedIRI="ex:Teapot"/>
        <ObjectIntersectionOf>
            <Class abbreviatedIRI="ex:Pot"/>
            <ObjectSomeValuesFrom>
                <ObjectProperty abbreviatedIRI="ex:madeOf"/>
                <Class abbreviatedIRI="ex:Clay"/>
            </ObjectSomeValuesFrom>
            <ObjectExactCardinality cardinality="1">
                <ObjectInverseOf><ObjectProperty abbreviatedIRI="ex:isPartOf"/></ObjectInverseOf>
                <ObjectUnionOf><Class abbreviatedIRI="ex:Lid"/><Class abbreviatedIRI="ex:Cork"/></ObjectUnionOf>
            </ObjectExactCardinality>
        </ObjectIntersectionOf>
    </SubClassOf>
```

Annotations follow the same rules:

```xml
    <SubClassOf>
        <Annotation>
            <Annotation>
                <AnnotationProperty abbreviatedIRI="dcterms:creator"/>
                <Literal xml:lang="en">The shop on the corner</Literal>
            </Annotation>
            <AnnotationProperty abbreviatedIRI="skos:note"/>
            <Literal xml:lang="en">Agreed on 3 March.</Literal>
        </Annotation>
        <Annotation><AnnotationProperty abbreviatedIRI="ex:source"/><IRI>https://example.com/rules</IRI></Annotation>
        <Class abbreviatedIRI="ex:Teapot"/>
        <Class abbreviatedIRI="ex:Pot"/>
    </SubClassOf>
```

A long text stays on its line:

```xml
    <AnnotationAssertion>
        <AnnotationProperty abbreviatedIRI="skos:definition"/>
        <AbbreviatedIRI>ex:Teapot</AbbreviatedIRI>
        <Literal xml:lang="en">A pot with a spout, a lid and a handle, in which tea is brewed and from which it is poured into cups.</Literal>
    </AnnotationAssertion>
```

An opened axiom reads back as the same axiom, and writing that again gives the
same text. The added line breaks and spaces count for
`WriteLimits::event_bytes`.

## Memory

`Config::with_memory_budget` sets how many bytes the reader may hold in its
two working buffers: the input buffer, and the tables that spare repeated
IRIs a second parse. The budget changes speed and memory, never which events
are read or when one is returned: an event is returned as soon as its bytes
have arrived, whatever the size of the buffer.

```rust
use owl_xml_codec::{Config, MemoryBudget, MemoryBudgetError};

fn frugal(config: Config) -> Result<Config, MemoryBudgetError> {
    config.with_memory_budget(MemoryBudget::new(16 * 1024))
}
```

`MemoryBudget` and `MemoryBudgetError` come from
[`memory-budget`](https://docs.rs/memory-budget/latest/memory_budget/reader/),
which the other codecs share. The smallest budget,
`Config::MINIMUM_MEMORY_BUDGET`, is 512 bytes, and less is refused with
`MemoryBudgetError`. Below 64 KiB the input buffer gets the whole budget,
because small IRI tables cost more time than they save. From 64 KiB on, the
tables get half, up to their full size. The default,
`Config::DEFAULT_MEMORY_BUDGET`, is 2.9 MB: an input buffer of 8 KiB and
full IRI tables, which grow only as a document uses distinct IRIs. An input
buffer larger than 8 KiB starts at 8 KiB and doubles only while reads fill
it, so a slow source never pays for a large budget.

Time relative to the default, and peak heap (median of six hosted runners:
AMD EPYC 9V74, Intel Xeon 8370C, 8573C and 6975P-C, and Neoverse-N2). The
first document has 25 MB and 40,000 distinct names, the second 84 names used
200,000 times:

| Budget | Many names, in memory | Many names, `tokio::fs` | Few names, in memory | Peak heap, many names, in memory | Peak heap, few names |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 512 B | 1.02 | 3.5 | 1.23 | 5.5 KB | 3.4 KB |
| 2 KiB | 1.01 | 1.54 | 1.22 | 7.0 KB | 4.9 KB |
| 4 KiB | 1.00 | 1.16 | 1.22 | 9.1 KB | 6.9 KB |
| 8 KiB | 1.00 | 0.99 | 1.22 | 13.2 KB | 11.0 KB |
| 16 KiB | 1.00 | 0.91 | 1.21 | 21.3 KB | 19.2 KB |
| 32 KiB | 1.00 | 0.85 | 1.21 | 37.7 KB | 35.6 KB |
| 64 KiB | 1.01 | 0.87 | 1.00 | 63.3 KB | 54.8 KB |
| 128 KiB | 1.00 | 0.83 | 1.00 | 122 KB | 87.6 KB |
| 1 MiB | 0.98 | 0.79 | 1.00 | 952 KB | 546 KB |
| default | 1.00 | 1.00 | 1.00 | 2,297 KB | 33.3 KB |

The tables save a fifth of the time where a document repeats few names, and
nothing where it has more names than they hold. Every read of a
`tokio::fs::File` is a round trip to another thread, so there a larger input
buffer pays, and the file holds a buffer of the same size.

The budget is not a cap on the reader's heap. The current XML event, the
declarations, the open elements and the axiom being read depend on the
document and come on top of it, within the limits of
[Untrusted input](#untrusted-input).

### Many documents

`OwlXmlReader::into_buffers` drops the source and all state of its document
and returns its `ReaderBuffers`; `OwlXmlReader::with_buffers` reads another
document in them. Nothing of the earlier document carries over, also when it
failed or was abandoned. An IRI is parsed only once for all documents that
bind its prefix to the same namespace, or have the same base.

```rust
use owl_xml_codec::{Config, Error, OntologyEvent, OwlXmlReader, ReaderBuffers};
use tokio::fs::File;

async fn count_axioms(files: Vec<(File, Config)>) -> Result<usize, Error> {
    let mut buffers = ReaderBuffers::new();
    let mut axioms = 0;
    for (file, config) in files {
        let mut reader = OwlXmlReader::with_buffers(file, config, buffers);
        while let Some(event) = reader.next_event().await? {
            axioms += usize::from(matches!(event, OntologyEvent::Axiom(_)));
        }
        buffers = reader.into_buffers();
    }
    Ok(axioms)
}
```

For documents of 1.5 to 5 KB that share many names, reuse saves about 7 % of
the time in memory and 3 % through `tokio::fs`. There, reading a file known
to be small with one `tokio::fs::read` and parsing it from memory takes a
third less time.

## Performance

`cargo bench --bench comparison` reads and writes a generated ontology of
180,097 axioms (27 MiB of OWL/XML) with this crate and with
[horned-owl](https://crates.io/crates/horned-owl) 7.1. The table lists the
best of five runs on two GitHub-hosted runners (AMD EPYC), from the
[competitor watch](.github/workflows/competitor-watch.yml) on 2026-12-17.

| Task | owl-xml-codec | horned-owl stream | horned-owl ontology |
| ---- | ------------- | ----------------- | ------------------- |
| Read, ms | 203.0 / 359.6 | 249.6 / 405.8 | 368.5 / 635.6 |
| Read, peak heap MiB | 1.3 | 16.7 | 57.5 |
| Write, ms | 76.0 / 83.8 | — | 147.0 / 202.5 |
| Write, peak heap MiB | 44.5 | — | 69.8 |

Before this work, the reader took 332 ms against horned-owl's 211 ms, and
the writer took 129 ms against 108 ms. The reader keeps its 8 KiB
read-ahead and awaits its source only when the next XML event is not
already buffered.

## Standards and conformance targets

Read and write [OWL 2 XML Serialization, Second Edition](https://www.w3.org/TR/2012/REC-owl2-xml-serialization-20121211/).

The shared RDF stack targets full [RDF 1.1](https://www.w3.org/TR/rdf11-concepts/) and
[RDF 1.2](https://www.w3.org/TR/rdf12-concepts/) support. Each RDF codec will
track applicable syntax, processing and round-trip evidence separately by
revision. Use pinned specification snapshots and official test suites, and
record draft revisions and unsupported cases explicitly. OWL codecs and
validators follow their OWL 2 specifications. The mapper owns conversion
between OWL structural values and RDF graphs.

These are implementation targets. Conformance will be reported with test evidence.

## Related projects

- [rdf-line-codec](https://github.com/legra-ai/rdf-line-codec)
- [rdf-turtle-codec](https://github.com/legra-ai/rdf-turtle-codec)
- [rdf-xml-codec](https://github.com/legra-ai/rdf-xml-codec)
- [rdf-jsonld-codec](https://github.com/legra-ai/rdf-jsonld-codec)
- [rdf-rdfa-codec](https://github.com/legra-ai/rdf-rdfa-codec)
- [owl-functional-codec](https://github.com/legra-ai/owl-functional-codec)
- [owl-manchester-codec](https://github.com/legra-ai/owl-manchester-codec)
- [owl-rdf-mapping](https://github.com/legra-ai/owl-rdf-mapping)
- [owl-profile-validator](https://github.com/legra-ai/owl-profile-validator)

See the [OWL ecosystem map](https://github.com/legra-ai/owl-structural-model/blob/main/ECOSYSTEM.md).

The codec reads and writes SameIndividual and DifferentIndividuals with
named individuals, preserving source order and repeated occurrences.
`Config::with_individual_operand_limit` bounds the individuals per axiom.

DataPropertyAssertion and NegativeDataPropertyAssertion support named properties and named individuals. Literals share the OWL/XML annotation literal codec.

The class-expression reader and writer support nested ObjectIntersectionOf, ObjectUnionOf, and ObjectComplementOf wherever they already accept complex class operands. Existing per-axiom node, nesting depth, and writer event limits apply. ObjectMinCardinality, ObjectMaxCardinality, and ObjectExactCardinality use arbitrary-size integers. An omitted filler becomes owl:Thing in the shared model, and the writer emits that filler explicitly.

DataPropertyDomain, DataPropertyRange, DatatypeDefinition, and FunctionalDataProperty support axiom annotations. DataPropertyDomain and ClassAssertion reuse the supported class expressions, including ObjectOneOf with named individuals. Class assertions support axiom annotations. DataPropertyRange and DatatypeDefinition share a data range grammar supporting named datatypes and nested DataIntersectionOf, DataUnionOf, DataComplementOf, and DataOneOf. The reader's node and depth limits bound that nesting, and the writer uses its event byte and depth limits. DataOneOf preserves lexical forms and repeated literals. DatatypeRestriction preserves the named datatype, facet IRIs and exact literal values. Datatype-specific facet validity is a semantic validation concern. SubDataPropertyOf, EquivalentDataProperties, and DisjointDataProperties support named data properties. The per-axiom node limit bounds list operands.

DataSomeValuesFrom and DataAllValuesFrom preserve the ordered data property list and reuse the data range grammar. DataHasValue preserves its literal and metadata. Per-axiom node limits bound property lists.

DataMinCardinality, DataMaxCardinality, and DataExactCardinality reuse arbitrary-size cardinalities and the supported data range grammar. An omitted range becomes rdfs:Literal and is emitted explicitly.
