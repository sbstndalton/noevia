//! services#159: a family-group mention counts when one family member is asked about. Both ways.

use diary_entity_focus::{classify, Entity, Kind};

fn asked() -> Entity {
    Entity {
        name: "Alder Brannock".into(),
        keys: vec!["alder".into(), "brannock".into()],
    }
}

#[test]
fn the_family_counts() {
    for text in [
        "Dinner with the Brannocks at the harbour.",
        "The Brannocks have moved their mooring.",
        "Saw The Brannocks at the slip.",
    ] {
        let kind = classify(text, &asked()).map(|(kind, _)| kind);
        assert_eq!(kind, Ok(Some(Kind::Partial)), "{text}");
    }
}

#[test]
fn another_family_does_not() {
    for text in [
        "Dinner with the Brennocks at the harbour.",
        "The Pennicks have moved their mooring.",
    ] {
        let kind = classify(text, &asked()).map(|(kind, _)| kind);
        assert_ne!(kind, Ok(Some(Kind::Partial)), "{text}");
    }
}
