//! noevia-services#163: given-name idioms and the asked family's event are not another person.
use diary_entity_focus::{asked_entities, identified_people, Error};

#[test]
fn idioms_and_the_family_event_name_nobody() -> Result<(), Error> {
    let asked = asked_entities("Where does Alder Brannock keep the boat?")?;
    for text in [
        "Jack Frost this morning.",
        "Dawn Chorus walk.",
        "Jack Russell barked all night.",
        "Woke to Jack Frost this morning.",
        "Up early for the Dawn Chorus walk.",
        "Summer Brannocks fete.",
        "Went to the Summer Brannocks fete.",
    ] {
        assert!(identified_people(text, Some(&asked))?.is_empty(), "{text}");
    }
    for text in [
        "Alder Hollis came round.",
        "Grace Brannock came.",
        "Bob Marley on the radio all day.",
        "Wren Brannocks fixed the boat.",
        "Went sailing with Summer Brannock.",
    ] {
        assert!(!identified_people(text, Some(&asked))?.is_empty(), "{text}");
    }
    Ok(())
}
