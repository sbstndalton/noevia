"""noevia#3511: short questions about where an answer came from still carry the earlier person (after svc#184).
Synthetic names."""
from __future__ import annotations

import pytest

from agent import entity_focus as ef

ASKED = "What kite colour does Alder Brannock fly?"


@pytest.mark.parametrize("message", [
    "Where did you get this?",
    "Is this right?",
    "Which entry is this from?",
    "Where did you get it from?",
    "Where have you found this?",
    "But is it really right?",
    "What diary entry is it in?",
    "Which entry did this come from?",
    "Is this in my diary?",
])
def test_a_provenance_follow_up_carries_the_earlier_person(message):
    assert [e.name for e in ef.carried_entities(message, [ASKED])] == ["Alder Brannock"]


@pytest.mark.parametrize("message", [
    "Where did you get this lamp?",
    "Is this right for a sourdough starter?",
    "Is it right to prune roses now?",
    "Which entry fee is it from March?",
    "Where did you get this week's tides?",
    "Is this in my diary app settings?",
    "Did I get it right?",
    "Can I get it done today?",
    "What is this?",
])
def test_a_general_question_still_carries_nothing(message):
    assert ef.carried_entities(message, [ASKED]) == []
