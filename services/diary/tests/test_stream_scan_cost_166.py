"""services#166 items 3 and 7: the leading-reasoning scan is not repeated over the whole reply on every delta."""
from __future__ import annotations

import json
import random

import httpx
import pytest

from agent import llm


def _client(pieces):
    def handler(request):
        body = "".join("data: " + json.dumps({"choices": [{"delta": {"content": p}}]}) + "\n\n" for p in pieces)
        body += 'data: {"choices": [{"delta": {}, "finish_reason": "stop"}]}\n\ndata: [DONE]\n\n'
        return httpx.Response(200, headers={"content-type": "text/event-stream"}, content=body.encode())
    client = llm.LLMClient("http://synthetic.invalid/v1", chat_model="synthetic-model")
    client._client = httpx.Client(base_url="http://synthetic.invalid/v1", transport=httpx.MockTransport(handler))
    return client


class _Counting:
    def __init__(self, pattern):
        self.pattern, self.chars = pattern, 0

    def match(self, text, pos=0):
        self.chars += len(text) - pos
        return self.pattern.match(text, pos)


@pytest.mark.parametrize("reply", [
    "<think>" + "step " * 400 + "</think>The boat is at the north quay.",   # long unclosed reasoning (item 7)
    "The boat is at the north quay. " * 70,                                  # a long answer (item 3)
])
@pytest.mark.parametrize("emits", [True, False])
def test_the_reply_is_not_rescanned_per_delta(monkeypatch, reply, emits):
    block, opener = _Counting(llm._THINK_LEAD_BLOCK_RE), _Counting(llm._THINK_LEAD_OPEN_RE)
    monkeypatch.setattr(llm, "_THINK_LEAD_BLOCK_RE", block)
    monkeypatch.setattr(llm, "_THINK_LEAD_OPEN_RE", opener)
    events = []
    _client(list(reply))._stream_completion([], None, 0.1, 1024, None, None, events.append if emits else None)
    assert block.chars + opener.chars < 12 * len(reply)


_PARTS = ["<think>", "</think>", "<thinking>", "</thinking>", "<THINK>", "</Think>", " ", "\n", "<", ">", "<thin",
          "king", "word", "a>b", "</", "."]


def test_streamed_deltas_are_the_stripped_reply_for_any_chunking():
    rng = random.Random(166)
    for _ in range(600):
        reply = "".join(rng.choice(_PARTS) for _ in range(rng.randint(1, 14))) + "x" * rng.choice([0, 140, 300])
        pieces, at = [], 0
        while at < len(reply):
            step = rng.randint(1, 6)
            pieces.append(reply[at:at + step])
            at += step
        # what the whole-reply scan gives at each delta (the 128 characters held back for the log marker)
        sent, expected, content = 0, [], ""
        for piece in pieces:
            content += piece
            shown = llm.strip_reasoning(content, final=False).lstrip()
            end = max(sent, len(shown) - 128)
            if end > sent:
                expected.append(shown[sent:end])
                sent = end
        events = []
        _client(pieces)._stream_completion([], None, 0.1, None, None, None, events.append)
        assert [e["text"] for e in events if e["type"] == "delta"] == expected, repr(reply)
