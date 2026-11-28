"""#2940: the streamed exchange retries a model server that has not answered yet (refused connection,
connect timeout, 5xx while a model loads) before failing, like chat(alive=...) does. Synthetic data only."""

import threading
import time

import httpx
import pytest

from agent.llm import EmptyAnswerError, LLMClient

SSE = ('data: {"choices":[{"delta":{"content":"QA synthetic answer"}}]}\n\n'
       'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\ndata: [DONE]\n\n')


def _client(steps, sleeps, retries=3):
    calls = []

    def handler(request):
        calls.append(request)
        step = steps[min(len(calls), len(steps)) - 1]
        if isinstance(step, type) and issubclass(step, Exception):
            raise step("synthetic", request=request)
        status, body = step
        ctype = "text/event-stream" if status == 200 else "text/plain"
        return httpx.Response(status, headers={"content-type": ctype}, text=body)

    client = LLMClient("http://synthetic.invalid/v1", chat_model="synthetic-model", max_retries=retries, retry_backoff_s=0.5)
    client._client = httpx.Client(base_url="http://synthetic.invalid/v1", transport=httpx.MockTransport(handler))
    client._sleep = sleeps.append
    return client, calls


@pytest.fixture
def sleeps():
    """This client's backoff waits only (#3150): patching the process-wide time.sleep also recorded
    other threads' sleeps. Each client the test makes records into it (`_client(..., sleeps)`)."""
    return []


@pytest.mark.parametrize("first", [httpx.ConnectError, httpx.ConnectTimeout, (503, "Loading model"), (500, "x")])
def test_a_cold_start_failure_is_retried_and_the_answer_streams_once(first, sleeps):
    client, calls = _client([first, (200, SSE)], sleeps)
    events = []
    reply = client.chat_stream([{"role": "user", "content": "QA"}], events.append)
    assert str(reply) == "QA synthetic answer"
    assert len(calls) == 2 and sleeps == [0.5]
    assert [e for e in events if e["type"] == "answer"] == [{"type": "answer", "text": "QA synthetic answer"}]


def test_retries_are_bounded_and_the_last_failure_is_raised_unchanged(sleeps):
    client, calls = _client([httpx.ConnectError], sleeps, retries=3)
    with pytest.raises(httpx.ConnectError):
        client.chat_stream([{"role": "user", "content": "QA"}], lambda e: None)
    assert len(calls) == 3 and sleeps == [0.5, 1.0]


@pytest.mark.parametrize("status", [400, 404, 429])
def test_a_client_error_is_not_retried(status, sleeps):
    client, calls = _client([(status, "no")], sleeps)
    with pytest.raises(httpx.HTTPStatusError):
        client.chat_stream([{"role": "user", "content": "QA"}], lambda e: None)
    assert len(calls) == 1 and sleeps == []


def test_an_abandoned_call_is_not_sent_again(sleeps):
    class Gone:
        abandoned = True

        def __call__(self):
            pass

    client, calls = _client([(503, "Loading model"), (200, SSE)], sleeps)
    with pytest.raises(httpx.HTTPStatusError):
        client.chat_stream([{"role": "user", "content": "QA"}], lambda e: None, alive=Gone())
    assert len(calls) == 1


def test_an_empty_answer_is_still_refused_and_not_retried(sleeps):
    empty = 'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\ndata: [DONE]\n\n'
    client, calls = _client([(200, empty)], sleeps)
    with pytest.raises(EmptyAnswerError):
        client.chat_stream([{"role": "user", "content": "QA"}], lambda e: None)
    assert len(calls) == 1


def test_a_refused_model_listing_is_retried_too(sleeps):
    """With served-model resolution on, the listing is the first request a cold engine refuses."""
    listed = []

    def handler(request):
        if request.url.path.endswith("/models"):
            listed.append(request)
            if len(listed) == 1:
                raise httpx.ConnectError("synthetic", request=request)
            return httpx.Response(200, json={"data": [{"id": "synthetic-model"}]})
        return httpx.Response(200, headers={"content-type": "text/event-stream"}, text=SSE)

    client = LLMClient("http://synthetic.invalid/v1", chat_model="synthetic-model", max_retries=3,
                       retry_backoff_s=0.5, resolve_served_model=True)
    client._client = httpx.Client(base_url="http://synthetic.invalid/v1", transport=httpx.MockTransport(handler))
    client._sleep = sleeps.append
    assert str(client.chat_stream([{"role": "user", "content": "QA"}], lambda e: None)) == "QA synthetic answer"
    assert len(listed) == 2 and sleeps == [0.5]


def test_another_threads_sleep_is_not_recorded(sleeps):
    """#3150: a sleep elsewhere in the process while the retry runs is not this client's backoff."""
    stop = threading.Event()

    def noisy():
        while not stop.is_set():
            time.sleep(0.001)

    worker = threading.Thread(target=noisy, daemon=True)
    worker.start()
    try:
        client, calls = _client([(503, "Loading model"), (200, SSE)], sleeps)
        assert str(client.chat_stream([{"role": "user", "content": "QA"}], lambda e: None)) == "QA synthetic answer"
    finally:
        stop.set()
        worker.join(timeout=5)
    assert len(calls) == 2 and sleeps == [0.5]
