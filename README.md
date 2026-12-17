# owl-xml-codec

Rust reader and writer for a subset of OWL/XML.

`OwlXmlReader` streams a UTF-8 XML 1.0 subset over Tokio and yields one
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
defaults to at most 1024 members, configurable with
`with_property_chain_limit`. The two object property domain and range
axioms accept a named or inverse property and a named class.
Class, object-property, and data-property assertions accept named and scoped
anonymous individuals. The same individual syntax works in `SameIndividual`,
`DifferentIndividuals`, `ObjectOneOf`, and `ObjectHasValue`. Set the reader's
document scope with `Config::with_blank_node_scope` before reading anonymous
individuals. The writer takes the scope of a document's first anonymous individual as
its own: an NCName label of that scope is written as is unless it has the shape of an
encoding (`b` followed only by `0-9a-f_`); any other label becomes `b` + hex(label), and
a label of another scope `b` + hex(scope) + `_` + hex(label). IRIs follow inherited
`xml:base`, and abbreviated IRIs expand through that document's declarations.
Prefix names and abbreviated local parts follow the OWL 2 grammar (SPARQL 1.0
`PN_PREFIX` and a non-empty `PN_LOCAL`, no escapes), implemented by the
[`iri-namespace`](https://crates.io/crates/iri-namespace) `PrefixMap` with
`NameSyntax::OwlXml`. Prefix names are typed `PrefixLabel`s; a repeated or
invalid declaration fails with a typed `PrefixDeclarationError`.
Imports are delivered to the caller for resolution. Annotation assertions and
annotation-property hierarchy, domain, and range axioms preserve their typed
operands and leading axiom annotations. Anonymous annotation subjects and
values use the caller-provided document scope.

Input, individual XML events, import text, prefix storage, and n-ary class
axiom list operands have separate limits. The default class list limit is
1024, configurable with `Config::with_class_operand_limit`. The reader reads
XML only while the caller pulls, with at most 8 KiB of source read-ahead.
After an error it yields `Error::Failed`. Use a transactional consumer if a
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
typed error. The [pinned W3C OWL 2 Primer example](tests/w3c/SOURCE.md) round-trips all
113 axioms directly, including its two local namespace entities. The reader
supports a bounded internal DOCTYPE subset with plain-text general entities in
attribute values and element text. External subsets, parameter and
nested entities, and replacement markup are unsupported. Namespace declarations
are normalized before comparing names or applying scope. Full conformance suite
qualification remains open.

`OwlXmlWriter` writes the same ontology event subset. It emits UTF-8 with the
OWL namespace, escapes XML values, and writes absolute IRIs. An entity or
annotation IRI under a declared prefix is written as `abbreviatedIRI` or
`<AbbreviatedIRI>`; one without a valid prefixed name falls back to `IRI` or
`<IRI>`. It refuses IRIs
whose identity would change on XML Base resolution. It preserves source order and repeated class list operands. It bounds each encoded
event and the prefix declarations retained for abbreviation. Each write
awaits the Tokio sink, and `finish` closes the document and flushes the sink.
Invalid events fail before writing. Sink failures and cancelled writes stop
the writer and can leave a partial event.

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
The reader accepts up to 1024 individuals per axiom.

DataPropertyAssertion and NegativeDataPropertyAssertion support named properties and named individuals. Literals share the OWL/XML annotation literal codec.

The class-expression reader and writer support nested ObjectIntersectionOf, ObjectUnionOf, and ObjectComplementOf wherever they already accept complex class operands. Existing per-axiom node, nesting depth, and writer event limits apply. ObjectMinCardinality, ObjectMaxCardinality, and ObjectExactCardinality use arbitrary-size integers. An omitted filler becomes owl:Thing in the shared model, and the writer emits that filler explicitly.

DataPropertyDomain, DataPropertyRange, DatatypeDefinition, and FunctionalDataProperty support axiom annotations. DataPropertyDomain and ClassAssertion reuse the supported class expressions, including ObjectOneOf with named individuals. Class assertions support axiom annotations. DataPropertyRange and DatatypeDefinition share a data range grammar supporting named datatypes and nested DataIntersectionOf, DataUnionOf, DataComplementOf, and DataOneOf. The reader's node and depth limits bound that nesting, and the writer uses its event byte and depth limits. DataOneOf preserves lexical forms and repeated literals. DatatypeRestriction preserves the named datatype, facet IRIs and exact literal values. Datatype-specific facet validity is a semantic validation concern. SubDataPropertyOf, EquivalentDataProperties, and DisjointDataProperties support named data properties. The per-axiom node limit bounds list operands.

DataSomeValuesFrom and DataAllValuesFrom preserve the ordered data property list and reuse the data range grammar. DataHasValue preserves its literal and metadata. Per-axiom node limits bound property lists.

DataMinCardinality, DataMaxCardinality, and DataExactCardinality reuse arbitrary-size cardinalities and the supported data range grammar. An omitted range becomes rdfs:Literal and is emitted explicitly.
