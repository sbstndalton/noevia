"""services#184: a general question asked after a named one must not inherit the earlier person.

A conjunction "that" ("Is it true that it rained?") and the common verbs get / know / say / right, or the words
entry / diary, are not refer-back cues: only a demonstrative "that", and "it" / "this" beside a source or
verification word, are. Synthetic only: names come from a small seeded generator, never from a fixture.
"""
from __future__ import annotations

import random

import pytest

from agent import entity_focus as ef

_ONSETS = ["b", "d", "f", "g", "k", "l", "m", "n", "p", "r", "s", "t", "v", "br", "dr", "gr", "kl", "st", "tr"]
_VOWELS = ["a", "e", "i", "o", "u"]
_CODAS = ["", "n", "r", "l", "s", "m", "th", "ck"]


def _word(rng):
    return "".join(rng.choice(_ONSETS) + rng.choice(_VOWELS) + rng.choice(_CODAS) for _ in range(2)).title()


def _names(n=5, seed=184):
    rng, out = random.Random(seed), []
    while len(out) < n:
        given, surname = _word(rng), _word(rng)
        if len(surname) >= 6 and len(given) >= 4 and given.lower() not in ef._NOT_NAMES:
            out.append(f"{given} {surname}")
    return out


NAMES = _names()


def _q(name):
    return f"What kite colour does {name} fly?"


# General questions that only contain a conjunction "that" or one of the common words.
NOT_FOLLOW_UPS = [
    "Is it true that it rained?",
    "Was it true that the park was open?",
    "I think that we should go. What is the weather?",
    "Do you know if it will rain?",
    "Can I get it done today?",
    "Did I get it right?",
    "Can you say it again slowly?",
    "Do you say that the weather is nice?",
    "What is in this entry template?",
    "Is it in the diary app settings?",
]

# Real follow-ups to the previous exchange: still carry the earlier person.
FOLLOW_UPS = [
    "Is that true?",
    "Is that written in my diary, or are you inferring it?",
    "Where did you get that?",
    "Where is that recorded?",
    "Is it written in my diary?",
    "Are you sure about it?",
    "Did you infer this?",
    "Is that the right person?",
    "Is that the entry you mean?",
    "Is that it?",
]


@pytest.mark.parametrize("name", NAMES)
@pytest.mark.parametrize("message", NOT_FOLLOW_UPS)
def test_a_general_question_does_not_inherit_the_earlier_person(name, message):
    assert not ef.refers_back(message), message
    res = ef.analyse(message, [_q(name)])
    assert not res.carried and not res.active


@pytest.mark.parametrize("name", NAMES)
@pytest.mark.parametrize("message", FOLLOW_UPS)
def test_a_real_follow_up_still_carries_the_earlier_person(name, message):
    res = ef.analyse(message, [_q(name)])
    assert res.carried and [e.name for e in res.entities] == [name], message
