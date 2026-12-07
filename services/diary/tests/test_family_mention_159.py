"""services#159 (owner decision): a family-group mention ("the Brannocks") counts when one family member is asked about.

Both ways: the family's entry is kept; another family's or another person's is still dropped. Offline, synthetic rows.
"""
from __future__ import annotations

import pytest

from agent import entity_focus as ef

ASK = "Where does Alder Brannock keep the boat?"
EXACT = "Alder Brannock keeps the boat at the north slip."


def _row(text, score, day="2030-01-10"):
    return {"id": text[:8], "day": day, "header": "09:00 — Note", "text": text, "score": score}


def _focus(text, score):
    res = ef.focus_candidates(ASK, [_row(EXACT, 0.9), _row(text, score)])
    return [rank for rank, _ in res.kept], {rank: why for rank, _, why in res.removed}, res


@pytest.mark.parametrize("text", [
    "Dinner with the Brannocks at the harbour.",
    "The Brannocks have moved their mooring.",  # a capital "The" opening the sentence
    "Saw The Brannocks at the slip.",
])
@pytest.mark.parametrize("score", [0.85, 0.31])  # also far below the exact hit: never dropped for its score
def test_a_family_group_mention_counts_for_one_member(text, score):
    kept, removed, res = _focus(text, score)
    assert kept == [1, 2] and not removed
    assert 2 not in res.similar  # not offered as a different spelling


@pytest.mark.parametrize("text, score, reason", [
    ("Dinner with the Brennocks at the harbour.", 0.85, "near_name"),   # a near-spelled family
    ("Tom Hardy moved the mooring today.", 0.85, "other_person"),       # someone else
    ("Dinner with the Pennicks at the harbour.", 0.31, "below_margin"),  # another family
])
def test_another_family_or_person_does_not(text, score, reason):
    kept, removed, _ = _focus(text, score)
    assert kept == [1] and removed == {2: reason}
