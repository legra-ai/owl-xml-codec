//! What a DOCTYPE may make a reader keep.

use std::sync::Arc;

use super::LocalEntities;
use super::expansion::{Entity, MAX_EXPANDED_BYTES};
use crate::Error;

fn parse(subset: &str) -> Result<LocalEntities, Error> {
    LocalEntities::parse(&format!(" root [{subset}]"), false)
}

/// A long name that thousands of entities refer to must not be copied.
#[test]
fn entities_share_the_name_of_an_external_one() {
    let long = "n".repeat(10_000);
    let mut subset = format!("<!ENTITY {long} SYSTEM 'urn:x'><!ENTITY a '&{long};'>");
    for number in 0..1_000 {
        subset.push_str(&format!("<!ENTITY b{number} '&a;'>"));
    }
    let parsed = parse(&subset).unwrap();
    let names: Vec<_> = parsed
        .entities
        .values()
        .map(|entity| match entity {
            Entity::External(name) => name,
            _ => panic!("an external entity"),
        })
        .collect();
    assert_eq!(names.len(), 1_002);
    assert!(names.iter().all(|name| Arc::ptr_eq(name, names[0])));
}

/// The text before a reference that cannot be used is made for nothing, but
/// it takes time, so it counts.
#[test]
fn a_text_that_is_given_up_counts() {
    let big = "x".repeat(MAX_EXPANDED_BYTES / 4);
    for end in ["&e;", "&undeclared;", "&m;", "&#38;"] {
        let mut subset =
            format!("<!ENTITY big '{big}'><!ENTITY e SYSTEM 'urn:x'><!ENTITY m '&#60;b/>'>");
        for number in 0..2 {
            subset.push_str(&format!("<!ENTITY a{number} '&big;{end}'>"));
        }
        assert!(parse(&subset).is_ok(), "{end}");
        subset.push_str(&format!("<!ENTITY a2 '&big;{end}'>"));
        subset.push_str(&format!("<!ENTITY a3 '&big;{end}'>"));
        assert!(
            matches!(parse(&subset), Err(Error::EntityExpansionLimit { .. })),
            "{end}"
        );
    }
}
