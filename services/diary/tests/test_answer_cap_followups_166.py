"""services#166 follow-ups to the answer cap (#164/#165): a streamed answer that starts with whitespace, and a
summary the model server cut off. A local HTTP server stands in for the model; synthetic text only."""
import json
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import pytest

from agent.llm import ChatReply, LLMClient
from agent.pipeline import LoggingPipeline


def letters(n):
    return "".join(chr(97 + i % 26) for i in range(n))


class Stream:
    """A fake model server that streams `pieces` as content deltas, then stops."""

    def __init__(self, pieces):
        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *a):
                pass

            def do_POST(self):
                self.rfile.read(int(self.headers.get("Content-Length") or 0))
                self.send_response(200)
                self.send_header("Content-Type", "text/event-stream")
                self.end_headers()
                for piece in pieces:
                    self.wfile.write(("data: " + json.dumps({"choices": [{"delta": {"content": piece}}]}) + "\n\n").encode())
                self.wfile.write(("data: " + json.dumps({"choices": [{"delta": {}, "finish_reason": "stop"}]}) + "\n\n").encode())
                self.wfile.write(b"data: [DONE]\n\n")
                self.wfile.flush()

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.server.daemon_threads = True
        self.url = "http://127.0.0.1:%d/v1" % self.server.server_address[1]
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def stop(self):
        self.server.shutdown()
        self.server.server_close()


@pytest.mark.parametrize("lead", ["\n\n", "  ", " \n"])
@pytest.mark.parametrize("cap", [None, 1024])
def test_streamed_deltas_never_start_with_whitespace_the_saved_answer_lacks(lead, cap):
    body = letters(600)
    up = Stream([lead] + [body[i:i + 7] for i in range(0, len(body), 7)])
    client = LLMClient(up.url, chat_model="synthetic-model", max_retries=1)
    events = []
    try:
        reply = client.chat_stream([{"role": "user", "content": "Synthetic?"}], events.append, max_tokens=cap)
    finally:
        client.close()
        up.stop()
    answer = [e["text"] for e in events if e["type"] == "answer"][-1]
    deltas = "".join(e["text"] for e in events if e["type"] == "delta")
    assert answer == body and str(reply).strip() == body
    assert deltas, "the answer is long enough that deltas were streamed before the end"
    assert answer.startswith(deltas), repr(deltas[:12])


class _AuxStub:
    def __init__(self, reply):
        self.reply = reply

    def chat(self, **kwargs):
        return self.reply


class _Store:
    index_enabled = False


TEMPLATES = {"summarizer": "SUMMARIZE {assistant_message}"}


def test_a_cut_summary_falls_back_to_the_verbatim_answer():
    verbatim = "Synthetic assistant reply with the whole story, not cut."
    cut = ChatReply("A synthetic summary that stops mid-sen", "", True)
    out = LoggingPipeline(_Store(), None, _AuxStub(cut), TEMPLATES).summarize(verbatim)
    assert out == verbatim


def test_a_complete_summary_is_still_used():
    reply = ChatReply('"A synthetic summary."', "", False)
    assert LoggingPipeline(_Store(), None, _AuxStub(reply), TEMPLATES).summarize("Synthetic reply.") == "A synthetic summary."
