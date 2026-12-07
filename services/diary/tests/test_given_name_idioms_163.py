"""services#163: given-name idioms and the asked family's event are not another person. Synthetic names."""
from __future__ import annotations

import pytest

from agent import entity_focus as ef

ASK = "Where does Alder Brannock keep the boat?"


def _reasons(text):
    rows = [{"day": "2030-03-02", "header": "", "text": text, "score": 0.8},
            {"day": "2030-03-01", "header": "", "text": "Alder Brannock keeps the boat at the north quay.", "score": 0.79}]
    res = ef.focus_candidates(ASK, rows, limit=16)
    return {rank: why for rank, _, why in res.removed}


@pytest.mark.parametrize("text", [
    "Jack Frost this morning.",
    "Dawn Chorus walk.",
    "Jack Russell barked all night.",
    "Woke to Jack Frost this morning.",
    "Up early for the Dawn Chorus walk.",
    "Summer Brannocks fete.",
    "Went to the Summer Brannocks fete.",
])
def test_an_idiom_or_the_family_event_is_kept(text):
    assert _reasons(text) == {}


@pytest.mark.parametrize("text", [
    "Alder Hollis came round.",
    "Grace Brannock came.",
    "Bob Marley on the radio all day.",
    "Jack Hollis barked orders all night.",
    "Dr Frost rang.",
    "Wren Brannocks fixed the boat.",      # the possessive without an apostrophe (services#148, #160)
    "Had coffee with Wren Brannocks",
    "Went sailing with Summer Brannock.",  # a season word counts only with the family plural
])
def test_another_person_is_still_dropped(text):
    assert _reasons(text) == {1: "other_person"}
