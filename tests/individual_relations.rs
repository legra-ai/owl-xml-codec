use iri_rfc3987::Iri;
use owl_structural_model::{Axiom, Individual, OntologyId};
use owl_xml_codec::{Config, OntologyEvent as Event, OwlXmlWriter, WriteLimits, read};
use std::num::NonZeroUsize;

#[tokio::test]
async fn preserves_order_and_repeated_named_individuals() {
    let individuals = ["urn:b", "urn:a", "urn:b"]
        .map(|name| Individual::Named(Iri::parse_owned(name.to_owned()).unwrap()));
    let axioms: [Axiom; 2] = [
        Axiom::same_individual(individuals.to_vec()).unwrap(),
        Axiom::different_individuals(individuals.to_vec()).unwrap(),
    ];
    let mut writer = OwlXmlWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: NonZeroUsize::new(512).unwrap(),
            prefixes: 0,
        },
    );
    writer
        .write_event(&Event::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    for axiom in axioms {
        writer
            .write_event(&Event::Axiom(Box::new(axiom)))
            .await
            .unwrap();
    }
    writer.finish().await.unwrap();
    let output = writer.into_inner();
    let text = str::from_utf8(&output).unwrap();
    assert!(text.contains(r#"<SameIndividual><NamedIndividual IRI="urn:b"/><NamedIndividual IRI="urn:a"/><NamedIndividual IRI="urn:b"/></SameIndividual>"#));
    let mut decoded = Vec::new();
    let config = Config::new(
        Iri::parse_owned("urn:base".to_owned()).unwrap(),
        NonZeroUsize::new(4096).unwrap(),
    );
    read(output.as_slice(), &config, async |event| {
        if let Event::Axiom(axiom) = event {
            decoded.push(axiom);
        }
        Ok::<_, std::convert::Infallible>(())
    })
    .await
    .unwrap();
    assert_eq!(decoded.len(), 2);
    for axiom in decoded {
        match *axiom {
            Axiom::SameIndividual {
                individuals: found, ..
            }
            | Axiom::DifferentIndividuals {
                individuals: found, ..
            } => assert_eq!(found.as_slice(), &individuals),
            _ => panic!("wrong axiom"),
        }
    }
}

#[tokio::test]
async fn rejects_under_arity_and_excess_operands() {
    for (count, limited) in [(1, false), (1025, true)] {
        let member = r#"<NamedIndividual IRI="urn:i"/>"#;
        let input = format!(
            r#"<Ontology xmlns="http://www.w3.org/2002/07/owl#"><DifferentIndividuals>{}</DifferentIndividuals></Ontology>"#,
            member.repeat(count)
        );
        let config = Config::new(
            Iri::parse_owned("urn:base".to_owned()).unwrap(),
            NonZeroUsize::new(65536).unwrap(),
        );
        let result = read(input.as_bytes(), &config, async |_| {
            Ok::<_, std::convert::Infallible>(())
        })
        .await;
        if limited {
            assert!(matches!(
                result,
                Err(owl_xml_codec::Error::IndividualOperandLimit { limit: 1024 })
            ));
        } else {
            assert!(matches!(result, Err(owl_xml_codec::Error::Syntax(_))));
        }
    }
}
